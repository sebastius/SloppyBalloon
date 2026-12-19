"""The Lounge (thelounge.chat, v4) as a backend: The Lounge stays connected to IRC
and keeps the history; we talk to it as its web page does, with socket.io v4
(Engine.IO 4) over a web socket. Ported from the WHY2025 badge app.

  <- 0{"sid":...}  Engine.IO open             -> 40          connect to "/"
  <- 2             ping                       -> 3           pong
  <- 42["auth:start",hash]                    -> 42["auth:perform",{user,password|token,...}]
  <- 42["init",{networks:[{uuid,name,nick,channels:[...]}],token}]
  <- 42["msg",{chan,msg}] join part quit nick topic names users more channel:state ...
                                              -> 42["input",{target,text}] open names more
"""
import json
import time
from datetime import datetime, timezone
from urllib.parse import urlparse

import gi

gi.require_version("Soup", "3.0")
from gi.repository import Gio, GLib, Soup  # noqa: E402

from . import model  # noqa: E402
from .i18n import _  # noqa: E402
from .model import Buffer, Line  # noqa: E402

KINDS = {"message": model.PRIVMSG, "action": model.ACTION, "notice": model.NOTICE, "join": model.JOIN,
         "part": model.PART, "quit": model.QUIT, "kick": model.KICK, "nick": model.NICK, "topic": model.TOPIC,
         "mode": model.MODE, "mode_channel": model.MODE, "error": model.ERROR, "invite": model.INVITE,
         "motd": model.MOTD, "whois": model.WHOIS, "ctcp": model.CTCP, "ctcp_request": model.CTCP,
         "away": model.AWAY, "back": model.AWAY}


def parse_time(s):
    try:
        return datetime.strptime(s[:19], "%Y-%m-%dT%H:%M:%S").replace(tzinfo=timezone.utc).timestamp()
    except (TypeError, ValueError):
        return time.time()


class LoungeNet:
    """The backend object of one network inside a Lounge account."""

    def __init__(self, account, uuid):
        self.account, self.uuid = account, uuid

    def set_muted(self, buf, on):
        """The Lounge keeps muting itself (and shares it with its web page)."""
        if buf.lounge_id is not None:
            buf.muted = on
            self.account.emit("mute", {"target": buf.lounge_id, "setMutedTo": on})

    def lookup_host(self, nick):
        """The Lounge passes no USERHOST reply on: a WHOIS whose answer is kept out of sight."""
        self.account.host_lookups[nick.lower()] = time.monotonic()
        net = self.account.net_by_uuid.get(self.uuid)
        if net is not None:
            self.input(net.server, f"/whois {nick}")

    def request_bans(self, buf):
        self.input(buf, "/banlist")

    def set_topic(self, buf, text):
        if text:   # The Lounge's /topic takes the rest of the line as the topic; empty only shows it
            self.input(buf, "/topic " + text)

    def input(self, buf, text):
        if text.startswith("/") and not text.startswith("//"):
            cmd, _sp, rest = text[1:].partition(" ")
            cmd = cmd.lower()
            if cmd == "clear":
                buf.clear()
                return
            if cmd in ("appear", "appears", "look", "avatar") and self.account.app:
                self.account.app.appear(buf, rest)
                return
            if cmd in ("op", "deop", "voice", "devoice") and buf.kind == "channel" and any(
                    c in rest for c in "*?"):   # The Lounge knows no wildcards: name the people
                nicks = buf.expand_nicks(rest.split(), "o" if "op" in cmd else "v", not cmd.startswith("de"))
                if not nicks:
                    buf.add(Line(model.INFO, "", _("Nobody to give or take that mode")))
                    return
                text = f"/{cmd} " + " ".join(nicks)
        if text.startswith("//"):
            text = text[1:]
        target = buf.lounge_id if buf.lounge_id is not None else buf.network.server.lounge_id
        self.account.emit("input", {"target": target, "text": text})

    def say(self, buf, text, action=False):
        self.input(buf, ("/me " if action else "") + text.replace("\n", " "))

    def connect(self):
        self.account.emit("input", {"target": self.account.net_by_uuid[self.uuid].server.lounge_id,
                                    "text": "/connect"})

    def disconnect(self, reason=None, reconnect=False):
        self.account.emit("input", {"target": self.account.net_by_uuid[self.uuid].server.lounge_id,
                                    "text": "/disconnect" + (" " + reason if reason else "")})


class LoungeAccount:
    def __init__(self, session, cfg, app=None):
        self.session = session
        self.cfg = cfg
        self.app = app
        self.soup = Soup.Session()
        self.soup.set_user_agent("Sloppy Balloon")
        self.ws = None
        self.cancel = None
        self.state = "idle"
        self.error = ""
        self.ever_init = False
        self.last_msg_id = -1
        self.net_by_uuid = {}
        self.by_id = {}                 # lounge channel id -> Buffer
        self.host_lookups = {}          # lowercase nick -> when we asked (a quiet WHOIS)
        self.whois_windows = set()      # query ids The Lounge opened only to show a WHOIS in
        self.pending = {}               # id -> [msg] (live messages while history loads)
        self.want = False
        self.reconnect_id = 0
        self.backoff = 3
        self.ping_id = 0
        self.last_rx = 0
        # a status network until The Lounge tells us its networks
        self.status_net = None
        # file uploads, if the server has them turned on (its "configuration")
        self.upload_enabled = False
        self.upload_max = 0             # bytes; 0: no limit
        self.uploads = []               # waiting for a token: (name, ctype, data, done)

    # ------------------------------------------------------------ status
    def _status(self, text, error=False):
        self.error = text if error else ""
        nets = list(self.net_by_uuid.values())
        for n in nets:
            n.set_status(self.state == "on" and n.connected, text)
        if not nets:
            if not self.status_net:
                self.status_net = model.Network(self.cfg.get("name") or "The Lounge", self)
                self.status_net.config_id = self.cfg.get("id")
                self.session.add(self.status_net)
            self.status_net.set_status(False, text)
            self.status_net.server.add(Line(model.ERROR if error else model.INFO, "", text))

    # the status network's backend interface
    def input(self, buf, text):
        self.status_net.server.add(Line(model.ERROR, "", _("Not logged in to The Lounge")))

    def say(self, buf, text, action=False):
        self.input(buf, text)

    # ------------------------------------------------------------ connection
    def http_base(self):
        """The Lounge's web address, ending in a slash (uploads are relative to it)."""
        url = self.cfg.get("url", "").strip()
        if "://" not in url:
            url = "https://" + url
        return url if url.endswith("/") else url + "/"

    def upload(self, name, ctype, data, done):
        """Ask for an upload token (one per file), then POST the file; done(url, error)."""
        if not self.upload_enabled or self.state != "on":
            done(None, _("The Lounge does not take uploads right now"))
            return
        if self.upload_max and len(data) > self.upload_max:
            done(None, _("The file is larger than The Lounge allows ({mb:.1f} MB)").format(
                mb=self.upload_max / 1048576))
            return

        def timeout():
            for i, u in enumerate(self.uploads):
                if u[4] == tid:
                    del self.uploads[i]
                    done(None, _("The Lounge did not answer"))
                    break
            return False
        tid = GLib.timeout_add_seconds(20, timeout)
        self.uploads.append((name, ctype, data, done, tid))
        self.emit("upload:auth")

    def ws_url(self):
        url = self.cfg.get("url", "").strip()
        if "://" not in url:
            url = "https://" + url
        u = urlparse(url)
        scheme = "wss" if u.scheme == "https" else "ws"
        path = u.path or "/"
        if not path.endswith("/"):
            path += "/"
        return f"{scheme}://{u.netloc}{path}socket.io/?EIO=4&transport=websocket", f"{u.scheme}://{u.netloc}"

    def connect(self):
        self.want = True
        if self.ws or self.state == "connecting":
            return
        url, origin = self.ws_url()
        self.state = "connecting"
        self._status(_("Connecting to The Lounge…"))
        msg = Soup.Message.new("GET", url)
        if msg is None:
            self.state = "failed"
            self._status(_("Invalid address: {u}").format(u=self.cfg.get("url")), True)
            return
        if not self.cfg.get("verify_tls", True):
            msg.connect("accept-certificate", lambda *a: True)
        self.cancel = Gio.Cancellable()
        self.soup.websocket_connect_async(msg, origin, None, GLib.PRIORITY_DEFAULT, self.cancel, self._on_ws)

    def _on_ws(self, session, res):
        try:
            self.ws = session.websocket_connect_finish(res)
        except GLib.Error as e:
            self.ws = None
            self.state = "idle"
            if not e.matches(Gio.io_error_quark(), Gio.IOErrorEnum.CANCELLED):
                self._status(_("Cannot reach The Lounge: {e}").format(e=e.message), True)
                self._schedule()
            return
        self.ws.set_max_incoming_payload_size(64 * 1024 * 1024)
        self.ws.set_keepalive_interval(25)
        self.ws.connect("message", self._on_message)
        self.ws.connect("closed", self._on_closed)
        self.state = "auth"
        self.backoff = 3
        self.last_rx = time.monotonic()
        if not self.ping_id:
            self.ping_id = GLib.timeout_add_seconds(30, self._watchdog)

    def _watchdog(self):
        if not self.ws:
            self.ping_id = 0
            return False
        if time.monotonic() - self.last_rx > 90:
            self.ws.close(Soup.WebsocketCloseCode.NORMAL, None)
        return True

    def _on_closed(self, ws):
        self.ws = None
        for p in self.pending.values():
            p.clear()
        self.pending.clear()
        if self.state != "failed":
            self.state = "idle"
            self._status(_("Connection to The Lounge lost"), True)
            self._schedule()

    def _schedule(self):
        if not self.want or self.reconnect_id:
            return
        d = self.backoff
        self.backoff = min(60, self.backoff * 2)

        def go():
            self.reconnect_id = 0
            self.connect()
            return False
        self.reconnect_id = GLib.timeout_add_seconds(d, go)

    def disconnect(self, reason=None, reconnect=False):
        self.want = reconnect
        if self.cancel:
            self.cancel.cancel()
        if self.ws:
            self.state = "failed" if not reconnect else "idle"
            self.ws.close(Soup.WebsocketCloseCode.NORMAL, None)

    def send_raw(self, s):
        if self.ws and self.ws.get_state() == Soup.WebsocketState.OPEN:
            self.ws.send_text(s)

    def emit(self, event, data=None):
        arr = [event] if data is None else [event, data]
        self.send_raw("42" + json.dumps(arr, separators=(",", ":")))

    # ------------------------------------------------------------ protocol
    def _on_message(self, ws, kind, data):
        self.last_rx = time.monotonic()
        s = data.get_data().decode("utf-8", "replace")
        if not s:
            return
        t = s[0]
        if t == "0":
            self.send_raw("40")
        elif t == "2":
            self.send_raw("3")
        elif t == "4" and len(s) > 1:
            st = s[1]
            if st == "0":
                self.state = "auth"
            elif st == "4":
                self.state = "failed"
                self._status(_("The Lounge refused the connection"), True)
            elif st == "2":
                j = 2
                while j < len(s) and s[j].isdigit():
                    j += 1
                try:
                    arr = json.loads(s[j:])
                except ValueError:
                    return
                if arr and isinstance(arr[0], str):
                    try:
                        self.on_event(arr[0], arr[1] if len(arr) > 1 else None)
                    except Exception:
                        import traceback
                        traceback.print_exc()

    def _auth(self):
        d = {"user": self.cfg.get("user", "")}
        token = self.cfg.get("token")
        self.using_token = bool(token)
        if token:
            d.update(token=token, lastMessage=self.last_msg_id if self.ever_init else -1,
                     openChannel=None, hasConfig=False)   # False: send "configuration" (uploads)
        else:
            d["password"] = self.cfg.get("password", "")
        self.emit("auth:perform", d)
        self._status(_("Logging in to The Lounge…"))

    def on_event(self, ev, d):
        if ev == "auth:start":
            self._auth()
        elif ev == "auth:failed":
            if getattr(self, "using_token", False):
                self.cfg["token"] = ""
                if self.app:
                    self.app.save_lounge_token(self.cfg, "")
                if self.cfg.get("password"):
                    self._auth()
                    return
            self.state = "failed"
            self._status(_("Login to The Lounge failed: check user name and password"), True)
        elif ev == "init":
            self.on_init(d)
        elif ev == "configuration" and isinstance(d, dict):
            self.upload_enabled = bool(d.get("fileUpload"))
            m = d.get("fileUploadMaxFileSize")
            self.upload_max = int(m) if isinstance(m, (int, float)) and 0 < m < float("inf") else 0
        elif ev == "upload:auth" and isinstance(d, str) and self.uploads:
            from .upload import lounge_post
            name, ctype, data, done, tid = self.uploads.pop(0)
            GLib.source_remove(tid)
            lounge_post(self, d, name, ctype, data, done)
        elif ev == "sign-out":
            self.cfg["token"] = ""
            if self.app:
                self.app.save_lounge_token(self.cfg, "")
            self.state = "failed"
            self._status(_("Signed out of The Lounge"), True)
        elif ev == "msg":
            b = self.by_id.get(d.get("chan"))
            m = d.get("msg")
            if not b or not m:
                return
            text = m.get("text") or ""
            if text.startswith("Banlist") and text.endswith("empty") and b.kind == Buffer.CHANNEL:
                b.bans = []
                b.emit("bans")
                return
            if d.get("chan") in self.pending:
                self.pending[d["chan"]].append(m)
            else:
                self.show(b, m, False)
        elif ev == "more":
            b = self.by_id.get(d.get("chan"))
            if not b:
                return
            msgs = d.get("messages") or []
            if self.app:
                self.app.history_begin(b)
            for m in msgs:
                self.show(b, m, True)
            for m in self.pending.pop(d.get("chan"), []):
                self.show(b, m, False)
            b.history_done = True
            if self.app:
                self.app.history_end(b)
        elif ev == "join":
            net = self.net_by_uuid.get(d.get("network"))
            ch = d.get("chan")
            if net and ch and ch.get("type") == "special":
                self.special_list(net, ch.get("id"), ch.get("special"), ch.get("name", ""), ch.get("data"))
            elif net and ch:
                b = self.add_channel(net, ch, False)
                if b and ch.get("type") == "query" and self.app and self.app.whois_asked(net, b.name):
                    self.whois_windows.add(b.lounge_id)   # shown in the WHOIS dialog instead
                elif b and d.get("shouldOpen") and self.app:
                    self.app.want_open(net, b.name)
        elif ev == "part":
            b = self.by_id.pop(d.get("chan"), None)
            if b:
                b.network.remove_buffer(b)
        elif ev == "quit":
            net = self.net_by_uuid.pop(d.get("network"), None)
            if net:
                for b in list(net.buffers.values()):
                    self.by_id.pop(b.lounge_id, None)
                self.session.remove(net)
        elif ev == "network":
            for n in d.get("networks", []):
                self.add_network(n, False)
        elif ev == "nick":
            net = self.net_by_uuid.get(d.get("network"))
            if net:
                old = net.nick
                net.nick = d.get("nick", net.nick)
                if self.app and old:
                    self.app.cast.rename(old, net.nick)
                net.emit("nick")
        elif ev == "mute":
            b = self.by_id.get(d.get("target"))
            if b is not None:
                b.muted = bool(d.get("status"))
                if b.muted:
                    b.unread = 0
                b.emit("state")
        elif ev == "topic":
            b = self.by_id.get(d.get("chan"))
            if b:
                b.topic = d.get("topic", "")
                b.emit("topic")
        elif ev == "names":
            b = self.by_id.get(d.get("id"))
            if b:
                b.members.clear()
                for u in d.get("users", []):
                    if u.get("nick"):
                        modes = u.get("modes") or u.get("mode") or ""
                        b.add_member(u["nick"], "".join(modes), away=bool(u.get("away")))
                b.emit("members")
        elif ev == "users":
            b = self.by_id.get(d.get("chan"))
            if b and b.kind == Buffer.CHANNEL:
                self.emit("names", {"target": b.lounge_id})
        elif ev == "channel:state":
            b = self.by_id.get(d.get("chan"))
            if b:
                b.joined = d.get("state") == 1
                b.emit("state")
        elif ev == "network:status":
            net = self.net_by_uuid.get(d.get("network"))
            if net:
                net.set_status(bool(d.get("connected")), _("Connected") if d.get("connected") else _("Disconnected"))
        elif ev == "network:name":
            net = self.net_by_uuid.get(d.get("uuid"))
            if net:
                net.name = d.get("name", net.name)
                net.server.name = net.name
                net.server.emit("state")

    def on_init(self, d):
        token = d.get("token")
        if token:
            self.cfg["token"] = token
            self.cfg["password"] = ""
            if self.app:
                self.app.save_lounge_token(self.cfg, token)
        if self.status_net:
            self.session.remove(self.status_net)
            self.status_net = None
        seen_nets = set()
        seen = set()
        for n in d.get("networks", []):
            seen_nets.add(n.get("uuid"))
            for ch in n.get("channels", []):
                seen.add(ch.get("id"))
        for cid in list(self.by_id):
            if cid not in seen:
                b = self.by_id.pop(cid)
                if b.kind != Buffer.SERVER:
                    b.network.remove_buffer(b)
        for uuid in list(self.net_by_uuid):
            if uuid not in seen_nets:
                self.session.remove(self.net_by_uuid.pop(uuid))
        for n in d.get("networks", []):
            self.add_network(n, True)
        self.ever_init = True
        self.state = "on"
        for net in self.net_by_uuid.values():
            net.set_status(net.connected, _("Connected") if net.connected else _("Network offline"))

    def add_network(self, n, history):
        uuid = n.get("uuid")
        net = self.net_by_uuid.get(uuid)
        if not net:
            net = model.Network(n.get("name") or "network", LoungeNet(self, uuid))
            net.uuid = uuid
            net.config_id = self.cfg.get("id")
            from .irc.protocol import ISupport
            net.isupport = ISupport()
            net.nick = n.get("nick")
            self.net_by_uuid[uuid] = net
            self.session.add(net)
        net.name = n.get("name") or net.name
        if n.get("nick") and n["nick"] != net.nick:
            net.nick = n["nick"]
            net.emit("nick")
        self._server_options(net, n.get("serverOptions") or {})
        st = n.get("status") or {}
        net.connected = bool(st.get("connected", True))
        for ch in n.get("channels", []):
            self.add_channel(net, ch, history)

    @staticmethod
    def _server_options(net, so):
        """serverOptions.PREFIX is {prefix: [{symbol, mode}, ...]} (or a plain list of those)."""
        pre = so.get("PREFIX")
        if isinstance(pre, dict):
            pre = pre.get("prefix")
        if isinstance(pre, list) and pre and all(isinstance(p, dict) for p in pre):
            syms = "".join(p.get("symbol", "") for p in pre)
            modes = "".join(p.get("mode", "") for p in pre)
            if syms and len(syms) == len(modes):
                net.isupport.prefix_chars, net.isupport.prefix_modes = syms, modes
        if so.get("CHANTYPES"):
            net.isupport.chantypes = "".join(so["CHANTYPES"])

    def special_list(self, net, cid, special, name, data):
        """The Lounge answers /banlist with a list window "Banlist for #channel": the bans go
        to the channel's ban list, and the window is closed again."""
        if special == "list_bans" and isinstance(data, list):
            b = net.buffer(name.rpartition(" ")[2])
            if b is not None:
                b.bans = [(x.get("hostmask", ""), x.get("banned_by", ""),
                           int(x["banned_at"]) // 1000 if x.get("banned_at") else None) for x in data]
                b.emit("bans")
            if cid is not None:
                self.emit("input", {"target": cid, "text": "/close"})

    def add_channel(self, net, ch, history):
        cid = ch.get("id")
        typ = ch.get("type")
        if cid is None or typ == "special":
            return None
        b = self.by_id.get(cid)
        new = b is None
        if new:
            if typ == "lobby":
                b = net.server
            else:
                b = net.add_buffer(ch.get("name", "?"), Buffer.QUERY if typ == "query" else Buffer.CHANNEL)
            b.lounge_id = cid
            self.by_id[cid] = b
        b.joined = typ != "channel" or ch.get("state") == 1
        b.topic = ch.get("topic", "")
        if "muted" in ch:
            b.muted = bool(ch["muted"])
        b.emit("topic")
        b.emit("state")
        if new:
            b.unread = ch.get("unread", 0) or 0
            b.highlights = ch.get("highlight", 0) or 0
            if typ == "channel":
                self.emit("names", {"target": cid})
        if new and history:
            self.pending[cid] = []
            self.emit("more", {"target": cid, "lastId": -1, "condensed": False})
        else:
            for m in ch.get("messages", []):
                self.show(b, m, True)
        return b

    def open(self, b):
        """The user looks at b: The Lounge marks it read."""
        if b.lounge_id is not None and self.state == "on":
            self.emit("open", b.lounge_id)
            if b.kind == Buffer.CHANNEL:
                self.emit("names", {"target": b.lounge_id})

    # ------------------------------------------------------------ messages
    def show(self, b, m, history):
        mid = m.get("id", -1)
        last = getattr(b, "_lounge_last", -1)
        if mid is not None and mid >= 0:
            if mid <= last:
                return
            b._lounge_last = mid
            self.last_msg_id = max(self.last_msg_id, mid)
        typ = m.get("type", "")
        text = m.get("text", "") or ""
        frm = (m.get("from") or {}).get("nick", "")
        me = bool(m.get("self"))
        when = parse_time(m.get("time"))
        kind = KINDS.get(typ, model.INFO)
        hl = bool(m.get("highlight"))
        if typ in ("join",):
            if not history:
                b.add_member(frm, host=m.get("hostmask"))
                b.emit("members")
            text = _("{n} joined").format(n=frm)
        elif typ in ("part", "quit"):
            if not history:
                b.remove_member(frm)
                b.emit("members")
            text = (_("{n} left") if typ == "part" else _("{n} quit")).format(n=frm) + (f" ({text})" if text else "")
        elif typ == "kick":
            tgt = (m.get("target") or {}).get("nick", "")
            text = _("{k} kicked {n} ({why})").format(k=frm, n=tgt, why=text)
        elif typ == "nick":
            new = m.get("new_nick", "")
            if not history:
                b.rename_member(frm, new)
                b.emit("members")
                if self.app:
                    self.app.cast.rename(frm, new)
            text = _("You are now known as {n}").format(n=new) if me else \
                _("{o} is now known as {n}").format(o=frm, n=new)
        elif typ == "topic":
            if not text:
                return
            text = _("{n} changed the topic to: {t}").format(n=frm, t=text) if frm else _("Topic: {t}").format(t=text)
        elif typ in ("mode", "mode_channel"):
            text = (_("{n} sets mode {m}").format(n=frm, m=text) if frm else _("Channel modes: {m}").format(m=text))
        elif typ == "invite":
            text = _("{n} invites you to {c}").format(n=frm, c=m.get("channel", ""))
        elif typ == "error":
            text = text or m.get("error", "error")
            if text.startswith("No such nick: ") and not history and self.app:
                self.app.on_whois(b.network, {"nick": text[len("No such nick: "):], "error": True})
        elif typ in ("ctcp_request", "chghost", "login", "logout", "topic_set_by", "raw", "away", "back"):
            return
        elif typ == "whois":
            w = m.get("whois") or {}
            who = str(w.get("nick", "")).lower()
            if w.get("ident") and w.get("hostname"):
                b.network.set_host(w.get("nick", ""), f"{w['ident']}@{w['hostname']}")
            asked = self.host_lookups.pop(who, None)
            if asked is not None and time.monotonic() - asked < 15 and not history:
                return
            if not history and self.app:
                info = dict(w)
                if isinstance(info.get("idle"), (int, float)):
                    info["idle"] = int(info["idle"])
                if isinstance(info.get("logon"), (int, float)):
                    info["logon"] = int(info["logon"])
                self.app.on_whois(b.network, info)
                if b.lounge_id in self.whois_windows:   # opened by The Lounge just for this
                    self.whois_windows.discard(b.lounge_id)
                    self.emit("input", {"target": b.lounge_id, "text": "/close"})
                    return
            text = " · ".join(f"{k}: {v}" for k, v in w.items() if isinstance(v, (str, int)) and v != "")
        elif typ == "ctcp":
            text = f"CTCP {frm}: {m.get('ctcpMessage', text)}"
        elif not text and typ not in KINDS:
            return
        line = Line(kind, frm, text, me, when=when, highlight=hl and not me, history=history)
        line.id = mid
        b.add(line)
