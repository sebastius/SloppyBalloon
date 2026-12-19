"""The Lounge (thelounge.chat, v4) as a backend: The Lounge stays connected to IRC
and keeps the history. The connection to it (the web socket, Socket.IO, logging in,
reconnecting) is the shared core's (core/src/lounge.rs); this turns The Lounge's events
into networks, channels and lines:

  <- init {networks:[{uuid,name,nick,channels:[...]}]}
  <- msg {chan,msg}, join part quit nick topic names users more channel:state ...
  -> input {target,text}, open, names, more
"""
import json
import sys
import time
from datetime import datetime, timezone

import gi

gi.require_version("Soup", "3.0")
from gi.repository import GLib, Soup  # noqa: E402

from . import model  # noqa: E402
from .irc.protocol import _core  # noqa: E402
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


class _Listener(_core.LoungeListener):
    """The core tells on its own threads: hand it to the GLib main loop, in order."""

    def __init__(self, acct):
        self.acct = acct

    def on_event(self, event):
        GLib.idle_add(self.acct._on_core, event)


class LoungeAccount:
    core = None                         # the core's LoungeConnection, made on connect()

    def __init__(self, session, cfg, app=None):
        self.session = session
        self.cfg = cfg
        self.app = app
        self.soup = Soup.Session()      # for uploads
        self.soup.set_user_agent("Sloppy Balloon")
        self.error = ""
        self.last_msg_id = -1
        self.net_by_uuid = {}
        self.by_id = {}                 # lounge channel id -> Buffer
        self.host_lookups = {}          # lowercase nick -> when we asked (a quiet WHOIS)
        self.whois_windows = set()      # query ids The Lounge opened only to show a WHOIS in
        self.pending = {}               # id -> [msg] (live messages while history loads)
        # a status network until The Lounge tells us its networks
        self.status_net = None
        # file uploads, if the server has them turned on (its "configuration")
        self.upload_enabled = False
        self.upload_max = 0             # bytes; 0: no limit
        self.uploads = []               # waiting for a token: (name, ctype, data, done)

    @property
    def state(self):
        """"on" once The Lounge let us in."""
        return "on" if self.core and self.core.is_logged_in() else "idle"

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

    # ------------------------------------------------------------ connection (in the core)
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

    def _core_config(self):
        c = self.cfg
        return _core.LoungeConfig(url=c.get("url", ""), user=c.get("user", ""),
                                  password=c.get("password") or None, token=c.get("token") or None,
                                  verify_tls=c.get("verify_tls", True))

    def connect(self):
        if self.core is None:
            self.core = _core.LoungeConnection(self._core_config(), _Listener(self))
        elif not self.core.is_connected():
            self.core.set_config(self._core_config())
        self.core.connect()

    def disconnect(self, reason=None, reconnect=False):
        if self.core:
            self.core.disconnect(reconnect)

    def emit(self, event, data=None):
        if self.core:
            self.core.emit(event, None if data is None else json.dumps(data, separators=(",", ":")))

    def _on_core(self, e):
        E = _core.LoungeEvent
        if isinstance(e, E.EVENT):
            try:
                self.on_event(e.name, None if e.data is None else json.loads(e.data))
            except Exception:
                import traceback
                traceback.print_exc()
        elif isinstance(e, E.TRACE):
            print(time.strftime("%Y-%m-%d %H:%M:%S"), f"[{self.cfg.get('name') or 'The Lounge'}]", e.text,
                  file=sys.stderr, flush=True)
        elif isinstance(e, E.CONNECTING):
            self._status(_("Connecting to The Lounge…"))
        elif isinstance(e, E.BAD_ADDRESS):
            self._status(_("Invalid address: {u}").format(u=e.url), True)
        elif isinstance(e, E.CONNECT_FAILED):
            self._status(_("Cannot reach The Lounge: {e}").format(e=e.message), True)
        elif isinstance(e, E.LOGGING_IN):
            self._status(_("Logging in to The Lounge…"))
        elif isinstance(e, E.LOGIN_FAILED):
            self._status(_("Login to The Lounge failed: check user name and password"), True)
        elif isinstance(e, E.REFUSED):
            self._status(_("The Lounge refused the connection"), True)
        elif isinstance(e, E.SIGNED_OUT):
            self._status(_("Signed out of The Lounge"), True)
        elif isinstance(e, E.TOKEN):
            self.cfg["token"] = e.token
            if e.token:
                self.cfg["password"] = ""
            if self.app:
                self.app.save_lounge_token(self.cfg, e.token)
        elif isinstance(e, E.LOST):
            for p in self.pending.values():
                p.clear()
            self.pending.clear()
            self._status(_("Connection to The Lounge lost"), True)
        return False

    # ------------------------------------------------------------ protocol
    def on_event(self, ev, d):
        if ev == "init":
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
                net.isupport.set_prefix(modes, syms)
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
            if mid > self.last_msg_id:
                self.last_msg_id = mid
                if self.core:
                    self.core.set_last_message(mid)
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
