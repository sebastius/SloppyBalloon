"""Bots for Sloppy Balloon's test setup: they keep the channels busy the way people do.

Each network in BOT_NETWORKS ("host:port host:port") gets BOT_COUNT bots. They register with
NickServ (and log in with it the next time), the first one registers the channels with
ChanServ and is their operator, and then each channel sees, every BOT_PACE seconds or so:
talk, actions, colours and bold, long lines, links, latin-1 text, nick changes, joins and
parts, quits, away, topics, voice and op, kicks and bans, notices and CTCPs.

People (anyone who is not a bot) can talk to the bots in a channel or in private:
  !help             what the bots can do
  !op / !voice      the bots give you ops or voice (in a channel)
  !kick / !ban      a bot kicks you, or bans you for 20 seconds
  !flood N          N lines quickly (at most 50)
  !topic TEXT       sets the topic
  !colours          a line in every colour
  !quiet / !busy    the bots stop talking in this channel, or start again
  !pm               a bot opens a private conversation with you
and a bot whose name you mention answers you.

Standard library only: python3 bots.py.
"""
import os
import base64
import random
import re
import signal
import socket
import threading
import time

NETWORKS = os.environ.get("BOT_NETWORKS", "127.0.0.1:16667").split()
COUNT = int(os.environ.get("BOT_COUNT", "6"))
PACE = float(os.environ.get("BOT_PACE", "6"))
PASSWORD = "botpass1"
OPER = ("admin", "testoper")   # the test servers' operator
CHANNELS = ["#test", "#comics", "#lobby"]
NAMES = ["alice", "bob", "carol", "dave", "erin", "frank", "grace", "heidi", "ivan", "judy", "mallory",
         "niaj", "olivia", "peggy", "rupert", "sybil", "trent", "victor", "walter", "zoe"]
TALK = [
    "hi everyone!", "morning", "anyone around?", "lol", "haha, yes", "I agree", "no way",
    "that is BRILLIANT", "WHAT", "hmm, let me think about that", "brb, coffee", "back",
    "did you see the new release?", "it works on my machine :)", "has anyone tried the comic view?",
    "I wonder how it picks the faces", "that's sad :(", "wow", "ok, I'm sold", "bye for now!",
    "the weather is lovely today", "who broke the build?", "not me", "I'm not sure that's right",
    "can you explain that again?", "thanks!", "you're welcome", "good point", "agreed :D",
    "this is a question?", "this is an exclamation!", "I LOVE THIS", "meh", ";)", ":P", "<3",
    "café, naïve, façade, Ærø, ½ price", "emoji too: 🎈🎉😀", "日本語も大丈夫？", "Ελληνικά", "русский текст",
    "a link: https://example.org/some/page?x=1", "pictures: https://picsum.photos/400/300.jpg",
    "\x02bold\x02, \x1ditalic\x1d, \x1funderline\x1f and \x034red\x03, \x0312blue\x03, \x033,8green on yellow\x03",
    "\x0304,01 warning \x0f back to normal",
]
LONG = ("This is a long line to see how the text wraps over more than one line and how a balloon "
        "grows when somebody has a lot to say, which happens on IRC more often than you would think, "
        "especially in the middle of the night when the discussions get philosophical and nobody "
        "wants to go to bed yet. ")
ACTIONS = ["waves", "laughs", "is thinking", "makes coffee", "dances", "hides behind the sofa",
           "reads the whole backlog", "shrugs", "nods", "falls asleep"]
TOPICS = ["Welcome to {c}: be nice", "{c}: testing Sloppy Balloon", "{c} | today: comics | tomorrow: more comics",
          "Topic with \x02bold\x02 and \x034colour\x03", "A very long topic: " + LONG.strip()]
QUITS = ["Leaving", "Ping timeout", "Client exited", "brb", "Quit: see you"]

lock = threading.Lock()
bot_nicks = set()          # every bot's current nick, lower case (all networks)


def lower(n):
    return n.lower()


class Bot:
    def __init__(self, net, host, port, name, chief):
        self.net, self.host, self.port, self.name, self.chief = net, host, port, name, chief
        self.nick = name
        self.sock = None
        self.ready = threading.Event()
        self.chans = {}            # channel -> {nick: prefix}
        self.quiet = set()
        self.away = False

    # ---------------------------------------------------------------- connection
    def run(self):
        while True:
            try:
                self.session()
            except OSError as e:
                print(f"[{self.net}] {self.nick}: {e}", flush=True)
            self.ready.clear()
            time.sleep(random.uniform(3, 8))

    def session(self):
        self.sock = socket.create_connection((self.host, self.port), timeout=300)
        self.chans.clear()
        self.nick = self.name
        self.sasl = False
        self.send("CAP LS 302")
        self.send(f"NICK {self.nick}")
        self.send(f"USER {self.name} 0 * :{self.name.title()} the bot")
        buf = b""
        while True:
            data = self.sock.recv(4096)
            if not data:
                raise OSError("closed by the server")
            buf += data
            while b"\n" in buf:
                raw, buf = buf.split(b"\n", 1)
                line = raw.rstrip(b"\r").decode("utf-8", "replace")
                if line:
                    self.handle(line)

    def send(self, line, enc="utf-8"):
        try:
            self.sock.sendall(line.encode(enc, "replace") + b"\r\n")
        except (OSError, AttributeError):
            pass

    def say(self, target, text):
        self.send(f"PRIVMSG {target} :{text}")

    # ---------------------------------------------------------------- incoming
    def handle(self, line):
        if line.startswith("@"):
            line = line.split(" ", 1)[1]
        prefix = ""
        if line.startswith(":"):
            prefix, line = line[1:].split(" ", 1)
        trail = None
        if " :" in line:
            line, trail = line.split(" :", 1)
        p = line.split()
        cmd, args = p[0].upper(), p[1:] + ([trail] if trail is not None else [])
        who = prefix.split("!")[0]
        if cmd == "PING":
            self.send("PONG :" + (args[0] if args else ""))
        elif cmd == "CAP" and len(args) > 1 and args[1] == "LS":
            caps = (args[-1] or "").split()
            want = [c for c in ("multi-prefix", "away-notify", "sasl") if c in caps or any(x.startswith(c + "=") for x in caps)]
            self.send(f"CAP REQ :{' '.join(want)}" if want else "CAP END")
        elif cmd == "CAP" and len(args) > 1 and args[1] == "ACK" and "sasl" in (args[-1] or "").split():
            self.send("AUTHENTICATE PLAIN")   # log in to the account the bot registered before
        elif cmd == "CAP" and len(args) > 1 and args[1] in ("ACK", "NAK"):
            self.send("CAP END")
        elif cmd == "AUTHENTICATE" and args and args[0] == "+":
            token = base64.b64encode(f"{self.name}\0{self.name}\0{PASSWORD}".encode()).decode()
            self.send(f"AUTHENTICATE {token}")
        elif cmd in ("903", "904", "905", "906", "907", "908"):
            self.sasl = cmd == "903"
            self.send("CAP END")
        elif cmd in ("433", "432"):
            self.nick = self.nick + "_"
            self.send(f"NICK {self.nick}")
        elif cmd == "001":
            self.nick = args[0]
            with lock:
                bot_nicks.add(lower(self.nick))
            if not getattr(self, "sasl", False):
                self.send(f"PRIVMSG NickServ :IDENTIFY {PASSWORD}")
            if self.chief:   # an IRC operator: may take ops where someone else got them first
                self.send(f"OPER {OPER[0]} {OPER[1]}")
            for c in CHANNELS:
                self.send(f"JOIN {c}")
            self.ready.set()
        elif cmd == "NOTICE" and lower(who) == "nickserv":
            text = (args[-1] or "").lower()
            if "is registered" in text or "protected" in text or "please identify" in text:
                # services came up after we did, or forgot us: log in now
                self.send(f"PRIVMSG NickServ :IDENTIFY {self.name} {PASSWORD}")
            elif "you are now identified" in text or "now logged in" in text or "password accepted" in text:
                if self.nick != self.name:
                    self.send(f"NICK {self.name}")
            elif ("not registered" in text or "isn't registered" in text or "doesn't exist" in text
                    or "does not exist" in text or "no such account" in text):
                self.send(f"PRIVMSG NickServ :REGISTER {PASSWORD} {self.name}@example.org")
            elif "registered" in text and ("now" in text or "created" in text) and self.chief:
                for c in CHANNELS:
                    self.send(f"PRIVMSG ChanServ :REGISTER {c}")
        elif cmd == "NOTICE" and lower(who) == "chanserv":
            pass
        elif cmd == "366" and self.chief and not self.is_op(args[1]):
            chan = args[1]
            self.send(f"SAMODE {chan} +o {self.nick}")
            threading.Timer(2, lambda: self.send(f"PRIVMSG ChanServ :REGISTER {chan}")).start()
        elif cmd == "353":
            chan = args[2]
            m = self.chans.setdefault(chan, {})
            for n in args[-1].split():
                pre = ""
                while n and n[0] in "~&@%+":
                    pre += n[0]
                    n = n[1:]
                m[n] = pre
        elif cmd == "JOIN":
            chan = args[0]
            if who == self.nick:
                self.chans[chan] = {}
                if self.chief:
                    self.send(f"PRIVMSG ChanServ :REGISTER {chan}")
            else:
                self.chans.setdefault(chan, {})[who] = ""
                if self.chief and not self.is_bot(who) and random.random() < 0.5:
                    self.say(chan, random.choice([f"welcome, {who}!", f"hi {who}", f"{who}: say !help to see what we can do"]))
        elif cmd == "PART":
            if who == self.nick:
                self.chans.pop(args[0], None)
            else:
                self.chans.get(args[0], {}).pop(who, None)
        elif cmd == "KICK":
            chan, victim = args[0], args[1]
            if victim == self.nick:
                self.chans.pop(chan, None)
                threading.Timer(random.uniform(2, 6), lambda: self.send(f"JOIN {chan}")).start()
            else:
                self.chans.get(chan, {}).pop(victim, None)
        elif cmd == "QUIT":
            for m in self.chans.values():
                m.pop(who, None)
        elif cmd == "NICK":
            new = args[0]
            if who == self.nick and new.lower().startswith("guest"):
                # renamed by NickServ: log in, then take the name back
                self.send(f"PRIVMSG NickServ :IDENTIFY {self.name} {PASSWORD}")
            if who == self.nick:
                with lock:
                    bot_nicks.discard(lower(self.nick))
                    bot_nicks.add(lower(new))
                self.nick = new
            for m in self.chans.values():
                if who in m:
                    m[new] = m.pop(who)
        elif cmd == "MODE" and args and args[0] in self.chans:
            self.modes(args[0], args[1:])
        elif cmd == "PRIVMSG":
            self.on_privmsg(who, args[0], args[-1] or "")

    def modes(self, chan, args):
        if not args:
            return
        sign, params = "+", args[1:]
        sym = {"q": "~", "a": "&", "o": "@", "h": "%", "v": "+"}
        for ch in args[0]:
            if ch in "+-":
                sign = ch
            elif ch in sym and params:
                n = params.pop(0)
                m = self.chans[chan]
                if n in m:
                    pre = m[n].replace(sym[ch], "")
                    m[n] = (sym[ch] + pre) if sign == "+" else pre
            elif ch in "beIkfjl" and params and not (ch == "l" and sign == "-"):
                params.pop(0)

    def is_bot(self, nick):
        with lock:
            return lower(nick) in bot_nicks

    def is_op(self, chan):
        return any(c in self.chans.get(chan, {}).get(self.nick, "") for c in "~&@%")

    def on_privmsg(self, who, target, text):
        if self.is_bot(who):
            return
        if text.startswith("\x01") and text.endswith("\x01"):
            ctcp = text.strip("\x01").split(" ", 1)
            if ctcp[0] == "VERSION":
                self.send(f"NOTICE {who} :\x01VERSION Sloppy Balloon test bot\x01")
            elif ctcp[0] == "PING":
                self.send(f"NOTICE {who} :{text}")
            elif ctcp[0] == "TIME":
                self.send(f"NOTICE {who} :\x01TIME {time.ctime()}\x01")
            return
        private = target == self.nick
        reply_to = who if private else target
        # one bot answers commands in a channel: the first one in it
        if not private and not self.first_in(target):
            if lower(self.nick) in lower(text):
                time.sleep(random.uniform(0.5, 2))
                self.say(target, random.choice([f"{who}: yes?", f"{who}: hello!", f"{who}: I'm only a bot, but: indeed.",
                                                f"{who}: you said: {text[:80]}"]))
            return
        if not text.startswith("!"):
            if private:
                self.say(who, random.choice(["hi! say !help to see what I can do", f"you said: {text[:200]}",
                                             "interesting", "tell me more"]))
            elif lower(self.nick) in lower(text):
                self.say(target, f"{who}: you called?")
            return
        cmd, _, rest = text[1:].partition(" ")
        cmd = cmd.lower()
        if cmd == "help":
            for line in __doc__.split("People")[1].split("and a bot")[0].strip().splitlines()[1:]:
                self.send(f"NOTICE {who} :{line.strip()}")
        elif cmd in ("op", "voice") and not private:
            self.send(f"MODE {target} +{cmd[0]} {who}")
        elif cmd == "kick" and not private:
            self.send(f"KICK {target} {who} :you asked for it")
        elif cmd == "ban" and not private:
            mask = f"{who}!*@*"
            self.send(f"MODE {target} +b {mask}")
            self.send(f"KICK {target} {who} :banned for 20 seconds")
            threading.Timer(20, lambda: self.send(f"MODE {target} -b {mask}")).start()
        elif cmd == "flood":
            try:
                n = max(1, min(50, int(rest or "10")))
            except ValueError:
                n = 10
            for i in range(n):
                self.say(reply_to, f"flood line {i + 1} of {n}: {random.choice(TALK)}")
                time.sleep(0.3)
        elif cmd == "topic" and not private:
            self.send(f"TOPIC {target} :{rest or random.choice(TOPICS).format(c=target)}")
        elif cmd in ("colours", "colors"):
            self.say(reply_to, "".join(f"\x03{i:02d},{(i + 8) % 16:02d} {i} " for i in range(16)) + "\x0f")
        elif cmd == "quiet" and not private:
            Bot.quiet_chans.add(target)
            self.say(target, "ok, we'll be quiet here (say !busy to wake us)")
        elif cmd == "busy" and not private:
            Bot.quiet_chans.discard(target)
            self.say(target, "we're back!")
        elif cmd == "pm":
            self.say(who, f"hello {who}, here I am")

    quiet_chans = set()

    def first_in(self, chan):
        return all(not self.is_bot(n) or lower(n) >= lower(self.nick)
                   for n in self.chans.get(chan, {}) if self.is_bot(n)) and self.nick in self.chans.get(chan, {})

    # ---------------------------------------------------------------- doing things
    def act(self, chan):
        """One thing in chan, as a person would."""
        if chan not in self.chans or chan in Bot.quiet_chans:
            return
        others = [n for n in self.chans[chan] if n != self.nick]
        people = [n for n in others if not self.is_bot(n)]
        r = random.random()
        if r < 0.45:
            text = random.choice(TALK)
            if people and random.random() < 0.15:
                text = f"{random.choice(people)}: {text}"
            elif others and random.random() < 0.15:
                text = f"{random.choice(others)}: {text}"
            self.say(chan, text)
        elif r < 0.55:
            self.say(chan, f"\x01ACTION {random.choice(ACTIONS)}\x01")
        elif r < 0.58:
            self.say(chan, LONG * random.randint(1, 3))
        elif r < 0.61:
            # latin-1, as old clients send
            self.send(f"PRIVMSG {chan} :ouderwetse tekst: café crème, à bientôt, ½ €", enc="cp1252")
        elif r < 0.64:
            self.send(f"NOTICE {chan} :a notice to the channel")
        elif r < 0.68:
            new = self.name + random.choice(["_", "|away", "^", "2"]) if self.nick == self.name else self.name
            self.send(f"NICK {new}")
        elif r < 0.72:
            self.send(f"PART {chan} :{random.choice(['bye', 'later', ''])}".rstrip(" :"))
            threading.Timer(random.uniform(3, 15), lambda: self.send(f"JOIN {chan}")).start()
        elif r < 0.74:
            self.away = not self.away
            self.send(f"AWAY :{random.choice(['lunch', 'meeting', 'sleeping'])}" if self.away else "AWAY")
        elif r < 0.76 and not self.chief:
            self.send(f"QUIT :{random.choice(QUITS)}")
        elif r < 0.80 and self.is_op(chan):
            self.send(f"TOPIC {chan} :{random.choice(TOPICS).format(c=chan)}")
        elif r < 0.86 and self.is_op(chan) and others:
            n = random.choice([o for o in others if self.is_bot(o)] or others)
            m = random.choice(["+v", "-v", "+o", "-o"])
            self.send(f"MODE {chan} {m} {n}")
        elif r < 0.89 and self.is_op(chan) and others:
            bots = [o for o in others if self.is_bot(o)]
            if bots:
                self.send(f"KICK {chan} {random.choice(bots)} :{random.choice(['behave', 'just testing', 'bye!'])}")
        elif r < 0.91 and self.is_op(chan):
            mask = f"*!*@{random.choice(['spam.example', 'troll.example'])}"
            self.send(f"MODE {chan} +b {mask}")
            threading.Timer(random.uniform(20, 120), lambda: self.send(f"MODE {chan} -b {mask}")).start()
        elif r < 0.94 and others:
            self.send(f"PRIVMSG {random.choice(others)} :\x01VERSION\x01")
        else:
            self.say(chan, random.choice(TALK))


def main():
    signal.signal(signal.SIGTERM, lambda *a: os._exit(0))   # PID 1 in a container: stop at once
    print(f"bots: {COUNT} per network on {NETWORKS}, pace {PACE}s", flush=True)
    bots = []
    for ni, net in enumerate(NETWORKS):
        host, _, port = net.rpartition(":")
        for i in range(COUNT):
            b = Bot(net, host, int(port), NAMES[i % len(NAMES)], chief=(i == 0))
            bots.append(b)
            threading.Thread(target=b.run, daemon=True).start()
            time.sleep(0.5)
    for net in NETWORKS:
        for chan in CHANNELS:
            threading.Thread(target=keep_busy, args=([b for b in bots if b.net == net], chan), daemon=True).start()
    while True:
        time.sleep(3600)


def keep_busy(bots, chan):
    """About every PACE seconds, one of the bots in chan does something there."""
    while True:
        time.sleep(random.expovariate(1 / PACE))
        live = [b for b in bots if b.ready.is_set() and chan in b.chans]
        if live:
            b = random.choice(live)
            try:
                b.act(chan)
            except Exception as e:   # a bot must never stop the others
                print(f"[{b.net}] {b.nick}: {e!r}", flush=True)

if __name__ == "__main__":
    main()
