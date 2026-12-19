"""An IRC connection on the GLib main loop: TLS, IRCv3 capabilities, SASL,
flood control, reconnects, CTCP, and the usual /commands."""
import base64
import platform
import sys
import time

from gi.repository import Gio, GLib, GObject

from .. import model
from ..i18n import _
from ..model import Buffer, Line
from . import protocol
from .protocol import ISupport, build

VERSION = "Sloppy Balloon IRC"
WANTED_CAPS = {"multi-prefix", "away-notify", "account-notify", "extended-join", "server-time", "message-tags",
               "chghost", "cap-notify", "invite-notify", "userhost-in-names", "setname", "account-tag"}


def is_highlight(net, text, words=()):
    if not net.nick:
        return False
    low = net.lower(protocol.strip(text))
    for w in [net.nick] + [x for x in words if x]:
        w = net.lower(w)
        i = low.find(w)
        while i >= 0:
            before = low[i - 1] if i else " "
            after = low[i + len(w)] if i + len(w) < len(low) else " "
            if not (before.isalnum() or before in "_-[]\\`^{}|") and not (after.isalnum() or after in "_-[]\\`^{}|"):
                return True
            i = low.find(w, i + 1)
    return False


class IrcConnection:
    """Backend for one IRC network. cfg: dict (see config.py)."""

    def __init__(self, session, cfg, app=None):
        self.cfg = cfg
        self.app = app
        self.net = model.Network(cfg.get("name") or cfg["host"], self)
        self.net.config_id = cfg.get("id")
        self.net.isupport = ISupport()
        self.net.nick = cfg.get("nick") or "balloon"
        self.session = session
        session.add(self.net)
        self.conn = None
        self.inp = None
        self.out = None
        self.cancel = None
        self.queue = []
        self.writing = False
        self.tokens = 6.0
        self.last_fill = time.monotonic()
        self.drain_id = 0
        self.ping_id = 0
        self.reconnect_id = 0
        self.backoff = 5
        self.last_rx = time.monotonic()
        self.pinged = False
        self.want_connected = False
        self.registered = False
        self.caps = set()
        self.cap_ls = {}
        self.cap_negotiating = False
        self.nick_tries = 0
        self.names_pending = set()
        self.bans_pending = {}
        self.host_lookups = set()
        self.whois_info = {}            # lowercase nick -> what the WHOIS replies said so far
        self.whois_target = None
        self.channel_keys = {}

    # ------------------------------------------------------------ helpers
    @property
    def words(self):
        return self.app.settings.get("highlight_words", []) if self.app else []

    def trace(self, text):
        """Connection events on stderr, to follow a flaky connection."""
        print(time.strftime("%Y-%m-%d %H:%M:%S"), f"[{self.net.name}]", text, file=sys.stderr, flush=True)

    def info(self, text, buf=None, kind=model.INFO, nick=""):
        (buf or self.net.server).add(Line(kind, nick, text))

    def buffer_for(self, name, create=True, kind=None):
        b = self.net.buffer(name)
        if b or not create:
            return b
        kind = kind or (Buffer.CHANNEL if self.net.is_channel(name) else Buffer.QUERY)
        return self.net.add_buffer(name, kind)

    # ------------------------------------------------------------ connecting
    def connect(self):
        self.want_connected = True
        if self.reconnect_id:
            GLib.source_remove(self.reconnect_id)
            self.reconnect_id = 0
        if self.conn:
            return
        host, port, tls = self.cfg["host"], int(self.cfg.get("port") or (6697 if self.cfg.get("tls", True) else 6667)), \
            self.cfg.get("tls", True)
        self.net.set_status(False, _("Connecting to {host}…").format(host=host))
        self.info(_("Connecting to {host}:{port}{tls}…").format(host=host, port=port, tls=" (TLS)" if tls else ""))
        client = Gio.SocketClient.new()
        client.set_tls(tls)
        client.set_timeout(30)
        if tls and not self.cfg.get("verify_tls", True):
            # SocketClient.connect() is a method of its own: connect the signal through GObject
            GObject.Object.connect(client, "event", self._on_client_event)
        self.cancel = Gio.Cancellable()
        self.trace(f"connecting to {host}:{port}{' (TLS)' if tls else ''}")
        client.connect_to_host_async(host, port, self.cancel, self._on_connected)

    def _on_client_event(self, client, event, connectable, conn):
        if event == Gio.SocketClientEvent.TLS_HANDSHAKING:
            conn.connect("accept-certificate", lambda *a: True)

    def _on_connected(self, client, res):
        try:
            self.conn = client.connect_to_host_finish(res)
        except GLib.Error as e:
            self.conn = None
            if not e.matches(Gio.io_error_quark(), Gio.IOErrorEnum.CANCELLED):
                self.trace(f"cannot connect: {e.message}")
                self.info(_("Cannot connect: {err}").format(err=e.message), kind=model.ERROR)
                self._schedule_reconnect()
            return
        # the 30 s timeout is for connecting only: Gio would also apply it to every read and drop a
        # quiet connection; _ping_check finds a dead one
        self.conn.get_socket().set_timeout(0)
        self.inp = Gio.DataInputStream.new(self.conn.get_input_stream())
        self.inp.set_newline_type(Gio.DataStreamNewlineType.ANY)
        self.out = self.conn.get_output_stream()
        self.registered = False
        self.caps = set()
        self.cap_ls = {}
        self.nick_tries = 0
        self.tokens = 6.0
        self.last_rx = time.monotonic()
        self.pinged = False
        self.net.set_status(False, _("Logging in…"))
        self.cap_negotiating = True
        self.send_now("CAP LS 302")
        if self.cfg.get("password"):
            self.send_now(build("PASS", self.cfg["password"]))
        self.send_now(build("NICK", self.cfg.get("nick") or "balloon"))
        self.send_now(build("USER", self.cfg.get("username") or (self.cfg.get("nick") or "balloon"), "0", "*",
                            self.cfg.get("realname") or "Sloppy Balloon user"))
        self._read()
        if not self.ping_id:
            self.ping_id = GLib.timeout_add_seconds(20, self._ping_check)

    def disconnect(self, reason=None, reconnect=False):
        self.want_connected = reconnect
        if self.conn and reason is not None:
            self.send_now(build("QUIT", reason or "Sloppy Balloon"))
            GLib.timeout_add(400, self._close)
        else:
            self._close()

    def _close(self, *_a):
        if self.cancel:
            self.cancel.cancel()
        if self.conn:
            try:
                self.conn.close(None)
            except GLib.Error:
                pass
        self.conn = self.inp = self.out = None
        self.queue.clear()
        self.writing = False
        self.registered = False
        for b in self.net.buffers.values():
            if b.kind == Buffer.CHANNEL and b.joined:
                b.joined = False
                b.emit("state")
        self.net.set_status(False, _("Disconnected"))
        if self.want_connected:
            self._schedule_reconnect()
        return False

    def _schedule_reconnect(self):
        if not self.want_connected or self.reconnect_id:
            return
        delay = self.backoff
        self.backoff = min(self.backoff * 2, 120)
        self.trace(f"reconnecting in {delay} s")
        self.info(_("Reconnecting in {n} seconds…").format(n=delay))
        self.net.set_status(False, _("Waiting to reconnect"))

        def go():
            self.reconnect_id = 0
            self.connect()
            return False
        self.reconnect_id = GLib.timeout_add_seconds(delay, go)

    def _lost(self, why):
        if self.conn:
            self.trace(f"connection lost: {why} (last data {time.monotonic() - self.last_rx:.0f} s ago)")
            self.info(_("Connection lost: {why}").format(why=why), kind=model.ERROR)
        self._close()

    def _ping_check(self):
        if not self.conn:
            self.ping_id = 0
            return False
        idle = time.monotonic() - self.last_rx
        if idle > 60 and not self.pinged:
            self.trace(f"quiet for {idle:.0f} s, sending PING")
        if idle > 240:
            self._lost(_("no answer from the server"))
        elif idle > 60 and not self.pinged:
            self.pinged = True
            self.send_now("PING :balloon")
        return True

    # ------------------------------------------------------------ reading
    def _read(self):
        if self.inp:
            self.inp.read_line_async(GLib.PRIORITY_DEFAULT, self.cancel, self._on_line)

    def _on_line(self, stream, res):
        try:
            data, _n = stream.read_line_finish(res)
        except GLib.Error as e:
            if not e.matches(Gio.io_error_quark(), Gio.IOErrorEnum.CANCELLED):
                self._lost(e.message)
            return
        if data is None:
            self._lost(_("closed by the server"))
            return
        self.last_rx = time.monotonic()
        self.pinged = False
        try:
            line = data.decode("utf-8")
        except UnicodeDecodeError:
            line = data.decode(self.cfg.get("fallback_encoding") or "latin-1", "replace")
        if line:
            msg = protocol.parse(line)
            if msg:
                try:
                    self.handle(msg)
                except Exception as e:  # never let one odd line kill the connection
                    import traceback
                    traceback.print_exc()
                    self.info(f"internal error on {line!r}: {e}", kind=model.ERROR)
        self._read()

    # ------------------------------------------------------------ writing
    def send_now(self, line):
        self._write(line)

    def send(self, line):
        """Queued with flood control (bursts of 6, then one line every 0.6 s)."""
        self.queue.append(line)
        self._drain()

    def _drain(self):
        now = time.monotonic()
        self.tokens = min(6.0, self.tokens + (now - self.last_fill) / 0.6)
        self.last_fill = now
        while self.queue and self.tokens >= 1:
            self.tokens -= 1
            self._write(self.queue.pop(0))
        if self.queue and not self.drain_id:
            def later():
                self.drain_id = 0
                self._drain()
                return False
            self.drain_id = GLib.timeout_add(600, later)

    def _write(self, line):
        if not self.out:
            return
        data = (line + "\r\n").encode("utf-8")
        self._outq = getattr(self, "_outq", [])
        self._outq.append(data)
        if not self.writing:
            self._write_next()

    def _write_next(self):
        if not self._outq or not self.out:
            self.writing = False
            return
        self.writing = True
        data = b"".join(self._outq)
        self._outq = []
        self.out.write_all_async(data, GLib.PRIORITY_DEFAULT, self.cancel, self._on_written)

    def _on_written(self, stream, res):
        try:
            stream.write_all_finish(res)
        except GLib.Error as e:
            self.writing = False
            if not e.matches(Gio.io_error_quark(), Gio.IOErrorEnum.CANCELLED):
                self._lost(e.message)
            return
        self._write_next()

    # ------------------------------------------------------------ incoming
    def handle(self, m):
        if m.command == "PING":
            self.send_now(build("PONG", *m.params) if m.params else "PONG")
            return
        fn = getattr(self, "on_" + m.command, None)
        if fn:
            fn(m)
        elif m.command.isdigit():
            self.on_numeric(m)

    def _self_line(self, m):
        return self.net.is_self(m.nick)

    # registration / caps
    def on_CAP(self, m):
        sub = m.param(1).upper()
        if sub == "LS":
            more = m.param(2) == "*"
            caps = m.params[3] if more else m.param(2)
            for c in caps.split():
                k, _e, v = c.partition("=")
                self.cap_ls[k] = v
            if more:
                return
            want = WANTED_CAPS & set(self.cap_ls)
            if self.cfg.get("sasl_user") and "sasl" in self.cap_ls:
                want.add("sasl")
            if want:
                self.send_now(build("CAP", "REQ", " ".join(sorted(want))))
            else:
                self._cap_end()
        elif sub == "ACK":
            acked = set(m.params[-1].split())
            for c in acked:
                if c.startswith("-"):
                    self.caps.discard(c[1:])
                else:
                    self.caps.add(c)
            if "sasl" in acked and self.cap_negotiating:
                mechs = self.cap_ls.get("sasl", "")
                if mechs and "PLAIN" not in mechs.split(","):
                    self.info(_("The server offers no SASL PLAIN"), kind=model.ERROR)
                    self._cap_end()
                else:
                    self.send_now("AUTHENTICATE PLAIN")
            elif self.cap_negotiating:
                self._cap_end()
        elif sub == "NAK":
            if self.cap_negotiating:
                self._cap_end()
        elif sub == "NEW":
            want = WANTED_CAPS & {c.partition("=")[0] for c in m.params[-1].split()}
            want -= self.caps
            if want:
                self.send_now(build("CAP", "REQ", " ".join(sorted(want))))
        elif sub == "DEL":
            for c in m.params[-1].split():
                self.caps.discard(c)

    def _cap_end(self):
        if self.cap_negotiating:
            self.cap_negotiating = False
            self.send_now("CAP END")

    def on_AUTHENTICATE(self, m):
        if m.param(0) == "+":
            user = self.cfg.get("sasl_user", "")
            pw = self.cfg.get("sasl_password", "")
            payload = base64.b64encode(f"{user}\0{user}\0{pw}".encode()).decode()
            for i in range(0, len(payload), 400):
                self.send_now("AUTHENTICATE " + payload[i:i + 400])
            if len(payload) % 400 == 0:
                self.send_now("AUTHENTICATE +")

    def on_numeric(self, m):
        n = int(m.command)
        p = m.params
        text = " ".join(p[1:])
        if n == 1:
            self.trace("logged in")
            self.registered = True
            self.backoff = 5
            self.net.nick = p[0]
            self.net.emit("nick")
            self.net.set_status(True, _("Connected"))
            self.info(m.params[-1])
            self._after_welcome()
        elif n in (2, 3, 4, 251, 252, 253, 254, 255, 265, 266, 250):
            if n != 4:
                self.info(" ".join(x for x in p[1:]))
        elif n == 5:
            self.net.isupport.update(p[1:-1])
            if self.net.isupport.network and self.cfg.get("name") in (None, "", self.cfg.get("host")):
                self.net.name = self.net.isupport.network
                self.net.server.emit("state")
        elif n in (375, 372, 376, 422):
            if self.app and not self.app.settings.get("show_motd", True):
                return
            self.info(p[-1], kind=model.MOTD)
        elif n == 332:
            b = self.buffer_for(p[1])
            b.topic = p[-1]
            b.emit("topic")
            b.add(Line(model.TOPIC, "", _("Topic: {t}").format(t=p[-1]), when=m.time))
        elif n == 333:
            b = self.net.buffer(p[1])
            if b:
                b.topic_by = p[2].split("!")[0]
        elif n == 353:
            b = self.net.buffer(p[2])
            if b:
                key = b.key
                if key not in self.names_pending:
                    self.names_pending.add(key)
                    b.members.clear()
                isup = self.net.isupport
                for item in p[3].split():
                    pre, nick = isup.split_prefix(item)
                    host = None
                    if "!" in nick:
                        nick, host = nick.split("!", 1)
                    b.add_member(nick, pre, host=host)
            else:
                self.info(text)
        elif n == 366:
            b = self.net.buffer(p[1])
            if b:
                self.names_pending.discard(b.key)
                b.emit("members")
        elif n in (311, 312, 313, 317, 318, 319, 330, 338, 378, 671, 276, 307, 320, 301, 314, 369):
            self._gather_whois(n, p)
            target = self.whois_target or self.net.server
            labels = {311: "{1} ({2}@{3}): {5}", 312: "{1} on {2} ({3})", 317: "{1} idle {2}s",
                      318: "{1}: end of WHOIS", 319: "{1} in {2}", 330: "{1} is logged in as {2}",
                      301: "{1} is away: {2}", 314: "{1} was {2}@{3}: {5}", 369: "{1}: end of WHOWAS"}
            fmt = labels.get(n)
            try:
                t = fmt.format(*p) if fmt else " ".join(p[1:])
            except IndexError:
                t = " ".join(p[1:])
            if n == 317 and len(p) > 2 and p[2].isdigit():
                s = int(p[2])
                t = _("{nick} is idle for {t}").format(nick=p[1], t=f"{s // 3600}h{s % 3600 // 60:02d}m{s % 60:02d}s")
            target.add(Line(model.WHOIS, "", t))
            if n in (318, 369):
                self.whois_target = None
        elif n == 302 and self.host_lookups:   # USERHOST: "nick=+user@host nick2*=-user@host"
            for item in p[-1].split():
                nick, _eq, uh = item.partition("=")
                nick = nick.rstrip("*")
                if self.net.lower(nick) in self.host_lookups:
                    self.host_lookups.discard(self.net.lower(nick))
                    self.net.set_host(nick, uh[1:])
        elif n == 367 and len(p) > 2:   # ban list: me chan mask [by time]
            b = self.net.buffer(p[1])
            if b:
                when = int(p[4]) if len(p) > 4 and p[4].isdigit() else None
                self.bans_pending.setdefault(b.key, []).append((p[2], p[3] if len(p) > 3 else "", when))
        elif n == 368:
            b = self.net.buffer(p[1])
            if b:
                b.bans = self.bans_pending.pop(b.key, [])
                b.emit("bans")
        elif n == 324:
            b = self.net.buffer(p[1])
            (b or self.net.server).add(Line(model.MODE, "", _("Channel modes: {m}").format(m=" ".join(p[2:]))))
        elif n == 329:
            pass
        elif n in (433, 432, 436, 437) and not self.registered:
            self.nick_tries += 1
            alt = self.cfg.get("alt_nick")
            base = self.cfg.get("nick") or "balloon"
            nick = alt if (alt and self.nick_tries == 1) else base + "_" * self.nick_tries
            self.info(_("Nickname {n} is taken, trying {m}").format(n=p[1] if len(p) > 1 else "", m=nick))
            self.send_now(build("NICK", nick[:30]))
        elif n in (900,):
            self.info(p[-1])
        elif n == 903:
            self.info(_("Logged in with SASL"))
            self._cap_end()
        elif n in (902, 904, 905, 906, 908):
            if n == 904:
                self.info(_("SASL login failed"), kind=model.ERROR)
            self._cap_end()
        elif n in (401, 406) and len(p) > 1 and self.net.lower(p[1]) in self.whois_info:
            self.whois_info.pop(self.net.lower(p[1]), None)
            if self.app:
                self.app.on_whois(self.net, {"nick": p[1], "error": True})
            self.net.server.add(Line(model.ERROR, "", " ".join(p[1:])))
        elif n in (401, 403, 404, 405, 406, 471, 473, 474, 475, 477, 482, 442, 443, 441, 461, 421, 433, 432):
            b = self.net.buffer(p[1]) if len(p) > 2 else None
            (b or self.net.server).add(Line(model.ERROR, "", " ".join(p[1:])))
        elif n == 305 or n == 306:
            self.info(p[-1])
        else:
            self.info(text)

    def _after_welcome(self):
        for cmd in self.cfg.get("perform", []):
            if cmd.strip():
                self.input(self.net.server, cmd.strip())
        chans = []
        seen = set()
        for c in list(self.cfg.get("autojoin", [])) + [b.name for b in self.net.buffers.values()
                                                       if b.kind == Buffer.CHANNEL]:
            name = c.split()[0] if c.split() else ""
            if name and self.net.lower(name) not in seen:
                seen.add(self.net.lower(name))
                chans.append(c)
        for c in chans:
            parts = c.split()
            key = parts[1] if len(parts) > 1 else self.channel_keys.get(self.net.lower(parts[0]))
            self.send(build("JOIN", parts[0], key) if key else build("JOIN", parts[0]))

    # messages
    def on_PRIVMSG(self, m, notice=False):
        target, text = m.param(0), m.param(1)
        nick = m.nick
        me = self._self_line(m)
        if not nick or ("." in nick and "!" not in (m.prefix or "") and not self.net.is_channel(target)
                        and notice):
            self.info(text, kind=model.NOTICE, nick=nick)
            return
        if text.startswith("\x01"):
            body = text.strip("\x01")
            cmd, _sp, arg = body.partition(" ")
            cmd = cmd.upper()
            if cmd == "ACTION":
                self._deliver(m, target, nick, arg, model.ACTION, me)
                return
            if notice:
                self.info(_("CTCP reply from {n}: {t}").format(n=nick, t=body), kind=model.CTCP)
                return
            self.info(_("CTCP {c} from {n}").format(c=cmd, n=nick), kind=model.CTCP)
            reply = {"VERSION": f"{VERSION} on {platform.system()}",
                     "PING": arg, "TIME": time.strftime("%a %b %d %H:%M:%S %Y"),
                     "CLIENTINFO": "ACTION CLIENTINFO PING TIME VERSION", "SOURCE": "https://github.com/"}.get(cmd)
            if reply is not None:
                self.send(build("NOTICE", nick, f"\x01{cmd} {reply}\x01".replace(" \x01", "\x01")))
            return
        self._deliver(m, target, nick, text, model.NOTICE if notice else model.PRIVMSG, me)

    def _deliver(self, m, target, nick, text, kind, me):
        if self.net.is_channel(target.lstrip(self.net.isupport.prefix_chars)):
            b = self.buffer_for(target.lstrip(self.net.isupport.prefix_chars))
        elif kind == model.NOTICE and not me:
            # notices from people go where we are, or to the server window
            b = self.net.buffer(nick) or (self.app.current_buffer_of(self.net) if self.app else None) \
                or self.net.server
        else:
            b = self.buffer_for(target if me else nick)
        hl = not me and is_highlight(self.net, text, self.words)
        b.add(Line(kind, nick, text, me, when=m.time, highlight=hl, extra={"tags": m.tags}))

    def on_NOTICE(self, m):
        self.on_PRIVMSG(m, notice=True)

    def on_JOIN(self, m):
        chan = m.param(0)
        b = self.buffer_for(chan, kind=Buffer.CHANNEL)
        if self._self_line(m):
            b.joined = True
            b.members.clear()
            b.emit("state")
            b.add(Line(model.JOIN, m.nick, _("You joined {c}").format(c=chan), True, when=m.time))
            if self.app:
                self.app.on_joined(b)
            return
        acc = m.param(1) if "extended-join" in self.caps else None
        b.add_member(m.nick, host=m.userhost, account=None if acc in (None, "*") else acc)
        b.emit("members")
        b.add(Line(model.JOIN, m.nick, _("{n} joined").format(n=m.nick), when=m.time,
                   extra={"host": m.userhost}))

    def on_PART(self, m):
        b = self.net.buffer(m.param(0))
        if not b:
            return
        why = m.param(1)
        if self._self_line(m):
            b.joined = False
            b.members.clear()
            b.emit("state")
            b.emit("members")
            b.add(Line(model.PART, m.nick, _("You left {c}").format(c=b.name), True, when=m.time))
            return
        b.remove_member(m.nick)
        b.emit("members")
        b.add(Line(model.PART, m.nick, _("{n} left").format(n=m.nick) + (f" ({why})" if why else ""), when=m.time))

    def on_QUIT(self, m):
        why = m.param(0)
        for b in list(self.net.buffers.values()):
            if b.remove_member(m.nick) or (b.kind == Buffer.QUERY and self.net.lower(b.name) == self.net.lower(m.nick)):
                b.emit("members")
                b.add(Line(model.QUIT, m.nick, _("{n} quit").format(n=m.nick) + (f" ({why})" if why else ""),
                           when=m.time))

    def on_KICK(self, m):
        b = self.net.buffer(m.param(0))
        if not b:
            return
        who, why = m.param(1), m.param(2)
        if self.net.is_self(who):
            b.joined = False
            b.members.clear()
            b.emit("state")
            b.add(Line(model.KICK, m.nick, _("{k} kicked you ({why})").format(k=m.nick, why=why), when=m.time))
        else:
            b.remove_member(who)
            b.add(Line(model.KICK, m.nick, _("{k} kicked {n} ({why})").format(k=m.nick, n=who, why=why),
                       when=m.time))
        b.emit("members")

    def on_NICK(self, m):
        old, new = m.nick, m.param(0)
        me = self._self_line(m)
        if me:
            self.net.nick = new
            self.net.emit("nick")
        if self.app:
            self.app.cast.rename(old, new)
        for b in list(self.net.buffers.values()):
            hit = b.rename_member(old, new)
            if b.kind == Buffer.QUERY and self.net.lower(b.name) == self.net.lower(old):
                other = self.net.buffer(new)
                if not other:
                    self.net.rename_buffer(b, new)
                hit = True
            if hit or (me and b.kind != Buffer.SERVER and b.joined):
                b.emit("members")
                txt = _("You are now known as {n}").format(n=new) if me else \
                    _("{o} is now known as {n}").format(o=old, n=new)
                b.add(Line(model.NICK, old, txt, me, when=m.time, extra={"new": new}))
        if me:
            self.info(_("You are now known as {n}").format(n=new), kind=model.NICK)

    def on_TOPIC(self, m):
        b = self.buffer_for(m.param(0))
        b.topic = m.param(1)
        b.topic_by = m.nick
        b.emit("topic")
        b.add(Line(model.TOPIC, m.nick, _("{n} changed the topic to: {t}").format(n=m.nick, t=m.param(1)),
                   self._self_line(m), when=m.time))

    def on_MODE(self, m):
        target = m.param(0)
        if not self.net.is_channel(target):
            self.info(_("Mode {m}").format(m=" ".join(m.params[1:])), kind=model.MODE)
            return
        b = self.net.buffer(target)
        if not b:
            return
        isup = self.net.isupport
        modes = m.param(1)
        args = m.params[2:]
        sign = "+"
        ai = 0
        changed = False
        for c in modes:
            if c in "+-":
                sign = c
                continue
            takes = c in isup.prefix_modes or c in isup.chanmodes[0] or c in isup.chanmodes[1] or \
                (c in isup.chanmodes[2] and sign == "+")
            arg = None
            if takes and ai < len(args):
                arg = args[ai]
                ai += 1
            if c in isup.prefix_modes and arg:
                mem = b.member(arg)
                if mem:
                    p = isup.mode_to_prefix(c)
                    if sign == "+" and p not in mem.prefix:
                        mem.prefix = "".join(x for x in isup.prefix_chars if x in mem.prefix + p)
                    elif sign == "-":
                        mem.prefix = mem.prefix.replace(p, "")
                    changed = True
        if changed:
            b.emit("members")
        b.add(Line(model.MODE, m.nick, _("{n} sets mode {m}").format(n=m.nick or self.net.name,
                                                                     m=" ".join(m.params[1:])), when=m.time))

    def on_INVITE(self, m):
        self.info(_("{n} invites you to {c}").format(n=m.nick, c=m.param(1)), kind=model.INVITE)

    def on_AWAY(self, m):
        for b in self.net.buffers.values():
            mem = b.member(m.nick)
            if mem:
                mem.away = bool(m.params)
                b.emit("members")

    def on_ACCOUNT(self, m):
        for b in self.net.buffers.values():
            mem = b.member(m.nick)
            if mem:
                mem.account = None if m.param(0) == "*" else m.param(0)

    def on_CHGHOST(self, m):
        pass

    def on_ERROR(self, m):
        self.trace(f"server says: {m.param(0)}")
        self.info(m.param(0), kind=model.ERROR)

    # ------------------------------------------------------------ outgoing
    def say(self, buf, text, action=False):
        if buf.kind == Buffer.SERVER:
            self.info(_("You can't talk in the server window; use /msg or /quote"), kind=model.ERROR)
            return
        if not self.conn:
            buf.add(Line(model.ERROR, "", _("Not connected")))
            return
        prefix = 400 - len(buf.name) - len(self.net.nick) - 80
        for piece in protocol.split_utf8(text, max(100, prefix)):
            if action:
                self.send(build("PRIVMSG", buf.name, f"\x01ACTION {piece}\x01"))
            else:
                self.send(build("PRIVMSG", buf.name, piece))
            buf.add(Line(model.ACTION if action else model.PRIVMSG, self.net.nick, piece, True))

    def _gather_whois(self, n, p):
        if len(p) < 2:
            return
        w = self.whois_info.setdefault(self.net.lower(p[1]), {"nick": p[1]})
        last = p[-1]
        if n in (311, 314) and len(p) > 5:
            w.update(ident=p[2], hostname=p[3], real_name=last)
            if n == 314:
                w["whowas"] = True
        elif n == 312 and len(p) > 2:
            w.update(server=p[2], server_info=last)
        elif n == 313:
            w["operator"] = last
        elif n == 317 and len(p) > 2 and p[2].isdigit():
            w["idle"] = int(p[2])
            if len(p) > 3 and p[3].isdigit():
                w["logon"] = int(p[3])
        elif n == 319:
            w["channels"] = (w.get("channels", "") + " " + last).strip()
        elif n == 330 and len(p) > 2:
            w["account"] = p[2]
        elif n == 671:
            w["secure"] = True
        elif n == 301:
            w["away"] = last
        elif n in (338, 378):
            w["actual_host"] = " ".join(p[2:])
        elif n in (318, 369):
            info = self.whois_info.pop(self.net.lower(p[1]), None)
            if info and len(info) > 1:
                if info.get("ident") and info.get("hostname"):
                    self.net.set_host(info["nick"], f"{info['ident']}@{info['hostname']}")
                if self.app:
                    self.app.on_whois(self.net, info)

    def lookup_host(self, nick):
        """Find out nick's user@host without a word in any window (USERHOST, reply 302)."""
        self.host_lookups.add(self.net.lower(nick))
        self.send(build("USERHOST", nick))

    def request_bans(self, buf):
        self.bans_pending.pop(buf.key, None)
        self.send(build("MODE", buf.name, "+b"))

    def set_topic(self, buf, text):
        self.send(build("TOPIC", buf.name, text))

    def input(self, buf, text):
        """A line typed into buf: /command or a message."""
        if not text:
            return
        if not text.startswith("/") or text.startswith("//"):
            self.say(buf, text[1:] if text.startswith("//") else text)
            return
        cmd, _sp, rest = text[1:].partition(" ")
        cmd = cmd.lower()
        args = rest.split()
        n = self.net
        if cmd in ("me", "action"):
            self.say(buf, rest, action=True)
        elif cmd in ("join", "j"):
            if not args:
                return
            chan = args[0] if n.is_channel(args[0]) else "#" + args[0]
            if len(args) > 1:
                self.channel_keys[n.lower(chan)] = args[1]
            self.send(build("JOIN", chan, *args[1:2]))
            if self.app:
                self.app.want_open(n, chan)
        elif cmd in ("part", "leave"):
            chan = args[0] if args and n.is_channel(args[0]) else buf.name
            why = rest[len(args[0]):].strip() if args and n.is_channel(args[0]) else rest
            self.send(build("PART", chan, why) if why else build("PART", chan))
        elif cmd in ("cycle", "rejoin"):
            self.send(build("PART", buf.name))
            self.send(build("JOIN", buf.name))
        elif cmd in ("msg", "m") and len(args) >= 2:
            body = rest.split(" ", 1)[1]
            target = args[0]
            if n.lower(target) in ("nickserv", "chanserv", "memoserv", "operserv", "hostserv") or target.startswith("*"):
                self.send(build("PRIVMSG", target, body))
                self.info(f"→ {target}: {body}", nick=n.nick)
            else:
                self.say(self.buffer_for(target), body)
        elif cmd in ("query", "q") and args:
            b = self.buffer_for(args[0], kind=Buffer.QUERY)
            if self.app:
                self.app.want_open(n, b.name)
            if len(args) > 1:
                self.say(b, rest.split(" ", 1)[1])
        elif cmd == "notice" and len(args) >= 2:
            self.send(build("NOTICE", args[0], rest.split(" ", 1)[1]))
            buf.add(Line(model.NOTICE, n.nick, f"→ {args[0]}: {rest.split(' ', 1)[1]}", True))
        elif cmd == "nick" and args:
            self.send(build("NICK", args[0]))
            if not self.registered:
                self.cfg["nick"] = args[0]
        elif cmd == "topic":
            if args and n.is_channel(args[0]):
                chan, t = args[0], rest[len(args[0]):].strip()
            else:
                chan, t = buf.name, rest
            self.send(build("TOPIC", chan, t) if t else build("TOPIC", chan))
        elif cmd in ("quote", "raw"):
            self.send(rest)
        elif cmd == "whois" and args:
            self.whois_target = buf
            self.send(build("WHOIS", args[0]))
        elif cmd == "whowas" and args:
            self.whois_target = buf
            self.send(build("WHOWAS", args[0]))
        elif cmd == "mode":
            if args and (n.is_channel(args[0]) or n.is_self(args[0])):
                self.send(build("MODE", *args))
            else:
                self.send(build("MODE", buf.name, *args))
        elif cmd in ("op", "deop", "voice", "devoice") and args:
            c = {"op": "+o", "deop": "-o", "voice": "+v", "devoice": "-v"}[cmd]
            nicks = buf.expand_nicks(args, c[1], c[0] == "+")
            if not nicks:
                self.info(_("Nobody to give or take that mode"), buf)
            m = n.isupport.raw.get("MODES", "")
            per = max(1, int(m)) if m.isdigit() else 3   # modes per MODE line the server takes
            for i in range(0, len(nicks), per):
                part = nicks[i:i + per]
                self.send(build("MODE", buf.name, c[0] + c[1] * len(part), *part))
        elif cmd == "kick" and args:
            self.send(build("KICK", buf.name, args[0], rest[len(args[0]):].strip() or n.nick))
        elif cmd == "ban" and args:
            self.send(build("MODE", buf.name, "+b", args[0] if "!" in args[0] or "@" in args[0] else args[0] + "!*@*"))
        elif cmd == "invite" and args:
            self.send(build("INVITE", args[0], args[1] if len(args) > 1 else buf.name))
        elif cmd == "away":
            self.send(build("AWAY", rest) if rest else "AWAY")
        elif cmd == "back":
            self.send("AWAY")
        elif cmd == "names":
            self.send(build("NAMES", args[0] if args else buf.name))
        elif cmd == "ctcp" and args:
            self.send(build("PRIVMSG", args[0], "\x01" + " ".join(a.upper() if i == 0 else a for i, a in
                                                               enumerate(args[1:])) + "\x01"))
        elif cmd == "ping" and args:
            self.send(build("PRIVMSG", args[0], f"\x01PING {int(time.time())}\x01"))
        elif cmd == "list":
            self.send(build("LIST", *args))
        elif cmd in ("quit", "disconnect"):
            self.disconnect(rest or "Sloppy Balloon")
        elif cmd in ("connect", "reconnect", "server"):
            if self.conn:
                self.disconnect("Reconnecting", reconnect=False)
            GLib.timeout_add(600, lambda: (self.connect(), False)[1])
        elif cmd in ("close", "wc"):
            if self.app:
                self.app.close_buffer(buf)
        elif cmd == "clear":
            buf.clear()
            if buf.comic:
                buf.comic.clear()
                buf.emit("cleared")
        elif cmd in ("appear", "appears", "look", "avatar"):
            if self.app:
                self.app.appear(buf, rest)
        elif cmd == "help":
            self.info(_("Commands: /join /part /msg /query /me /nick /topic /whois /mode /op /voice /kick /ban "
                        "/invite /away /back /notice /ctcp /ping /names /list /quote /close /clear "
                        "/appear <character> /connect /quit"), buf)
        else:
            # unknown: send it as a raw command, as most clients do
            self.send(text[1:])
