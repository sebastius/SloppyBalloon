"""Bots for the test setup's Matrix servers: they make the accounts (the bots' and the
testers': tester for this machine, mac for the Mac), a space with rooms, a private
conversation with each tester, and keep the rooms busy with what
Matrix has and IRC hasn't: edits, replies, reactions, deletions, threads, typing,
formatted text. Only the Python standard library.

MATRIX_SERVERS   name=url ..., e.g. "synapse=http://synapse-front:8008"; a server named
                 synapse makes its accounts through MAS (MAS_URL), others register with
                 REGISTRATION_TOKEN
MATRIX_PACE      about one action every this many seconds, per room

Talk to them: !help, !quiet, !busy, !flood N, !pm (alice answers).
"""

import base64
import json
import os
import random
import threading
import time
import urllib.error
import urllib.parse
import urllib.request

BOTS = ["alice", "bob", "carol", "dave", "erin", "frank"]
TESTERS = [("tester", "tester"), ("mac", "mac")]
PASSWORD = "botpassword"
PACE = float(os.environ.get("MATRIX_PACE", "6"))
MAS_URL = os.environ.get("MAS_URL", "http://mas:8080")
MAS_CLIENT = ("01JB00000000000000000000BT", "test-bots-secret")
REGISTRATION_TOKEN = os.environ.get("REGISTRATION_TOKEN", "balloontest")

LINES = [
    "Who left the 3D printer on?",
    "I did. It is printing a balloon.",
    "That balloon has been printing for three hours.",
    "Sloppy, then.",
    "I'll bring stroopwafels tonight!",
    "Coffee anyone?",
    "Did you see https://matrix.org/ today?",
    "I am HAPPY today :)",
    "That is sad :(",
    "Ha ha ha, LOL",
    "Why would anyone do that?",
    "Hello everybody!",
    "This is a long line to see how the balloons wrap when somebody has a lot to say, "
    "which happens more often than you would think in a hackerspace channel late at night.",
    "Ünïcödé: café, naïve, Ελληνικά, 日本語, עברית",
    "😀 🎈 🚀",
]
HTML = [
    ("This is **bold** and *italic*", "This is <strong>bold</strong> and <em>italic</em>"),
    ("Look at this `code`", "Look at this <code>code</code>"),
    ("A [link](https://example.org/)", 'A <a href="https://example.org/">link</a>'),
    ("> a quote\n\nand my answer", "<blockquote>a quote</blockquote><p>and my answer</p>"),
    ("~~struck~~ fixed", "<del>struck</del> fixed"),
]
EMOTES = ["waves", "makes coffee", "looks at the printer", "laughs"]
NOTICES = ["The printer is done.", "Reminder: meeting at eight."]
REACTIONS = ["👍", "😂", "🎈", "❤️", "👀"]
TOPICS = ["Testing Sloppy Balloon", "Balloons, comics and coffee", "Matrix test room"]


class Error(Exception):
    def __init__(self, status, body):
        super().__init__(f"{status}: {body}")
        self.status = status
        self.body = body


def http(method, url, body=None, headers=None, form=False):
    data = None
    headers = dict(headers or {})
    if body is not None:
        if form:
            data = urllib.parse.urlencode(body).encode()
            headers["Content-Type"] = "application/x-www-form-urlencoded"
        else:
            data = json.dumps(body).encode()
            headers["Content-Type"] = "application/json"
    req = urllib.request.Request(url, data=data, method=method, headers=headers)
    try:
        with urllib.request.urlopen(req, timeout=60) as r:
            raw = r.read()
            return json.loads(raw) if raw else {}
    except urllib.error.HTTPError as e:
        raw = e.read()
        try:
            body = json.loads(raw)
        except ValueError:
            body = {"raw": raw.decode(errors="replace")}
        raise Error(e.code, body) from None


class Client:
    def __init__(self, server, base, user, password):
        self.server, self.base, self.user, self.password = server, base, user, password
        self.token = None
        self.mxid = None
        self.txn = 0
        self.sent = {}  # room -> my recent event ids

    def call(self, method, path, body=None):
        headers = {"Authorization": f"Bearer {self.token}"} if self.token else {}
        return http(method, self.base + "/_matrix/client/v3" + path, body, headers)

    def login(self):
        r = http("POST", self.base + "/_matrix/client/v3/login", {
            "type": "m.login.password",
            "identifier": {"type": "m.id.user", "user": self.user},
            "password": self.password,
            "initial_device_display_name": "test bot",
        })
        self.token, self.mxid = r["access_token"], r["user_id"]

    def send(self, room, content, kind="m.room.message"):
        self.txn += 1
        txn = f"{int(time.time() * 1000)}-{self.txn}"
        r = self.call("PUT", f"/rooms/{q(room)}/send/{kind}/{txn}", content)
        if kind == "m.room.message" and "m.relates_to" not in content:
            self.sent.setdefault(room, []).append(r["event_id"])
            del self.sent[room][:-10]
        return r["event_id"]

    def state(self, room, kind, content, key=""):
        return self.call("PUT", f"/rooms/{q(room)}/state/{kind}/{q(key)}", content)

    def typing(self, room, on):
        self.call("PUT", f"/rooms/{q(room)}/typing/{q(self.mxid)}",
                  {"typing": on, "timeout": 8000} if on else {"typing": False})

    def join(self, room):
        return self.call("POST", f"/join/{q(room)}", {})["room_id"]

    def alias(self, alias):
        try:
            return self.call("GET", f"/directory/room/{q(alias)}")["room_id"]
        except Error as e:
            if e.status == 404:
                return None
            raise


def q(s):
    return urllib.parse.quote(s, safe="")


# --- accounts ---------------------------------------------------------------------------

def mas_token():
    basic = base64.b64encode(":".join(MAS_CLIENT).encode()).decode()
    r = http("POST", MAS_URL + "/oauth2/token",
             {"grant_type": "client_credentials", "scope": "urn:mas:admin"},
             {"Authorization": "Basic " + basic}, form=True)
    return r["access_token"]


def ensure_mas_user(name, password):
    h = {"Authorization": "Bearer " + mas_token()}
    try:
        user = http("GET", f"{MAS_URL}/api/admin/v1/users/by-username/{q(name)}", None, h)
    except Error as e:
        if e.status != 404:
            raise
        user = http("POST", MAS_URL + "/api/admin/v1/users", {"username": name}, h)
        http("POST", f"{MAS_URL}/api/admin/v1/users/{user['data']['id']}/set-password",
             {"password": password, "skip_password_check": True}, h)
        print(f"synapse: made {name}")


def ensure_registered(base, name, password):
    url = base + "/_matrix/client/v3/register"
    body = {"username": name, "password": password, "inhibit_login": True}
    try:
        http("POST", url, body)
        return
    except Error as e:
        if e.status == 400 and e.body.get("errcode") == "M_USER_IN_USE":
            return
        if e.status != 401:
            raise
        session = e.body.get("session")
    body["auth"] = {"type": "m.login.registration_token", "token": REGISTRATION_TOKEN,
                    "session": session}
    try:
        http("POST", url, body)
        print(f"{base}: made {name}")
    except Error as e:
        if e.body.get("errcode") != "M_USER_IN_USE":
            raise


def connect(server, base, name, password):
    while True:
        try:
            if server == "synapse":
                ensure_mas_user(name, password)
            else:
                ensure_registered(base, name, password)
            c = Client(server, base, name, password)
            c.login()
            return c
        except (Error, OSError) as e:
            print(f"{server}: {name} not in yet ({e}), trying again")
            time.sleep(5)


# --- the rooms --------------------------------------------------------------------------

def setup(alice, testers, others):
    host = alice.mxid.split(":", 1)[1]
    rooms = {}
    space = alice.alias(f"#balloon:{host}")
    if not space:
        space = alice.call("POST", "/createRoom", {
            "name": "Balloon Test", "room_alias_name": "balloon", "preset": "public_chat",
            "creation_content": {"type": "m.space"}, "topic": "The test space",
        })["room_id"]
    for name in ["test", "comics", "lobby"]:
        rid = alice.alias(f"#{name}:{host}")
        if not rid:
            rid = alice.call("POST", "/createRoom", {
                "name": name, "room_alias_name": name, "preset": "public_chat",
                "topic": random.choice(TOPICS),
            })["room_id"]
            alice.state(space, "m.space.child", {"via": [host]}, rid)
            alice.state(rid, "m.space.parent", {"via": [host], "canonical": True}, space)
        rooms[name] = rid
    for c in testers + others:
        for rid in [space] + list(rooms.values()):
            c.join(rid)
    # a private conversation between alice and each tester, once
    for tester in testers:
        dm(alice, tester)
    return rooms


def dm(alice, tester):
    try:
        direct = tester.call("GET", f"/user/{q(tester.mxid)}/account_data/m.direct")
    except Error as e:
        if e.status != 404:
            raise
        direct = {}
    if alice.mxid not in direct:
        rid = alice.call("POST", "/createRoom", {
            "preset": "trusted_private_chat", "is_direct": True, "invite": [tester.mxid],
        })["room_id"]
        tester.join(rid)
        direct[alice.mxid] = [rid]
        tester.call("PUT", f"/user/{q(tester.mxid)}/account_data/m.direct", direct)
        try:
            mine = alice.call("GET", f"/user/{q(alice.mxid)}/account_data/m.direct")
        except Error:
            mine = {}
        mine[tester.mxid] = [rid]
        alice.call("PUT", f"/user/{q(alice.mxid)}/account_data/m.direct", mine)
        name = tester.mxid[1:].split(":")[0]
        alice.send(rid, {"msgtype": "m.text", "body": f"Hi {name}! Say !help in a room."})


def text(c, room, reply_to=None, thread=None):
    if random.random() < 0.25:
        plain, html = random.choice(HTML)
        content = {"msgtype": "m.text", "body": plain, "format": "org.matrix.custom.html",
                   "formatted_body": html}
    else:
        content = {"msgtype": "m.text", "body": random.choice(LINES)}
    if thread:
        content["m.relates_to"] = {"rel_type": "m.thread", "event_id": thread,
                                   "is_falling_back": True,
                                   "m.in_reply_to": {"event_id": thread}}
    elif reply_to:
        content["m.relates_to"] = {"m.in_reply_to": {"event_id": reply_to}}
    return c.send(room, content)


def act(bots, room, recent):
    c = random.choice(bots)
    roll = random.random()
    target = random.choice(recent) if recent else None
    mine = c.sent.get(room) or []
    if roll < 0.40:
        c.typing(room, True)
        time.sleep(random.uniform(1, 3))
        recent.append(text(c, room))
    elif roll < 0.50 and target:
        recent.append(text(c, room, reply_to=target))
    elif roll < 0.58 and target:
        c.send(room, {"m.relates_to": {"rel_type": "m.annotation", "event_id": target,
                                       "key": random.choice(REACTIONS)}}, "m.reaction")
    elif roll < 0.64 and mine:
        old = mine[-1]
        new = random.choice(LINES)
        c.send(room, {"msgtype": "m.text", "body": "* " + new,
                      "m.new_content": {"msgtype": "m.text", "body": new},
                      "m.relates_to": {"rel_type": "m.replace", "event_id": old}})
    elif roll < 0.68 and mine:
        old = mine.pop()
        c.txn += 1
        c.call("PUT", f"/rooms/{q(room)}/redact/{q(old)}/r{int(time.time())}-{c.txn}",
               {"reason": "oops"})
    elif roll < 0.76 and target:
        text(c, room, thread=target)
    elif roll < 0.84:
        c.send(room, {"msgtype": "m.emote", "body": random.choice(EMOTES)})
    elif roll < 0.88:
        c.send(room, {"msgtype": "m.notice", "body": random.choice(NOTICES)})
    elif roll < 0.92:
        # alice made the rooms: only she may set the topic
        bots[0].state(room, "m.room.topic", {"topic": random.choice(TOPICS)})
    elif roll < 0.96:
        name = random.choice([c.user.capitalize(), c.user.capitalize() + " the Great"])
        c.call("PUT", f"/profile/{q(c.mxid)}/displayname", {"displayname": name})
    else:
        c.typing(room, True)
        time.sleep(5)
        c.typing(room, False)
    del recent[:-20]


# --- commands, through alice's sync ---------------------------------------------------

HELP = ("!help this text, !quiet the bots stop talking in this room, !busy they start "
        "again, !flood N N lines quickly (at most 50), !pm alice talks to you in private")


def listen(alice, bots, quiet):
    since = alice.call("GET", "/sync?timeout=0")["next_batch"]
    while True:
        try:
            r = alice.call("GET", f"/sync?timeout=30000&since={q(since)}")
        except (Error, OSError) as e:
            print(f"{alice.server}: sync: {e}")
            time.sleep(5)
            continue
        since = r["next_batch"]
        for rid, room in r.get("rooms", {}).get("join", {}).items():
            for ev in room.get("timeline", {}).get("events", []):
                if ev.get("type") != "m.room.message" or ev["sender"] in [b.mxid for b in bots]:
                    continue
                body = ev.get("content", {}).get("body", "").strip()
                command(alice, bots, rid, ev, body, quiet)
        for rid in r.get("rooms", {}).get("invite", {}):
            alice.join(rid)


def command(alice, bots, rid, ev, body, quiet):
    if body == "!help":
        alice.send(rid, {"msgtype": "m.notice", "body": HELP})
    elif body == "!quiet":
        quiet.add(rid)
        alice.send(rid, {"msgtype": "m.notice", "body": "We'll be quiet."})
    elif body == "!busy":
        quiet.discard(rid)
        alice.send(rid, {"msgtype": "m.notice", "body": "Back to work!"})
    elif body.startswith("!flood"):
        try:
            n = min(50, int(body.split()[1]))
        except (IndexError, ValueError):
            n = 10
        for i in range(n):
            random.choice(bots).send(rid, {"msgtype": "m.text", "body": f"flood {i + 1}/{n}"})
    elif body == "!pm":
        r = alice.call("POST", "/createRoom", {"preset": "trusted_private_chat",
                                               "is_direct": True, "invite": [ev["sender"]]})
        alice.send(r["room_id"], {"msgtype": "m.text", "body": "You wanted to talk?"})
    elif "alice" in body.lower():
        alice.send(rid, {"msgtype": "m.text", "body": "Yes?",
                         "m.relates_to": {"m.in_reply_to": {"event_id": ev["event_id"]}}})


def run(server, base):
    while True:
        try:
            busy(server, base)
        except Exception as e:  # noqa: BLE001 - a bot that falls over starts again
            print(f"{server}: {e!r}, starting again")
            time.sleep(10)


def busy(server, base):
    bots = [connect(server, base, name, PASSWORD) for name in BOTS]
    testers = [connect(server, base, *t) for t in TESTERS]
    rooms = setup(bots[0], testers, bots[1:])
    print(f"{server}: ready, rooms {', '.join(rooms)}")
    quiet = set()
    threading.Thread(target=listen, args=(bots[0], bots, quiet), daemon=True).start()
    recent = {rid: [] for rid in rooms.values()}
    while True:
        time.sleep(random.uniform(0.5, 1.5) * PACE / len(rooms))
        rid = random.choice(list(rooms.values()))
        if rid in quiet:
            continue
        try:
            act(bots, rid, recent[rid])
        except (Error, OSError) as e:
            print(f"{server}: {e}")
            time.sleep(2)


def main():
    servers = [s.split("=", 1) for s in os.environ.get("MATRIX_SERVERS", "").split()]
    threads = [threading.Thread(target=run, args=s, daemon=True) for s in servers]
    for t in threads:
        t.start()
    for t in threads:
        t.join()


if __name__ == "__main__":
    main()
