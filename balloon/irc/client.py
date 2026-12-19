"""An IRC network for the GTK app. The connection (TLS, IRCv3, SASL, flood control,
reconnecting) and what the server says (channels, members, lines, CTCP, WHOIS) are the shared
core's (core/src/conn.rs, core/src/irc.rs); its model is mirrored into balloon.model by
balloon.core_session. Here: the core's settings, and the usual /commands."""
import time

from .. import core_session, model
from ..i18n import _
from ..model import Buffer, Line
from .protocol import _core, build

VERSION = "Sloppy Balloon IRC"


class IrcConnection:
    """Backend for one IRC network. cfg: dict (see config.py)."""

    def __init__(self, session, cfg, app=None):
        self.cfg = cfg
        self.app = app
        self.session = session
        self.core = _core.IrcNetwork(core_session.session(), self._config())
        self.net = model.Network(cfg.get("name") or cfg["host"], self)
        self.net.config_id = cfg.get("id")
        self.net.nick = cfg.get("nick") or "balloon"
        core_session.mirror().track_network(self.core.id(), self.net)
        core_session.mirror().ensure(core_session.session().buffers(self.core.id())[0])
        session.add(self.net)
        if app is not None:
            app.settings.listeners.append(self._on_setting)

    def _config(self):
        c = self.cfg
        tls = c.get("tls", True)
        settings = self.app.settings if self.app else None
        conn = _core.ConnConfig(
            host=c["host"], port=int(c.get("port") or (6697 if tls else 6667)), tls=tls,
            verify_tls=c.get("verify_tls", True), password=c.get("password") or None,
            nick=c.get("nick") or "balloon", alt_nick=c.get("alt_nick") or None,
            username=c.get("username") or None, realname=c.get("realname") or None,
            sasl_user=c.get("sasl_user") or None, sasl_password=c.get("sasl_password") or None,
            fallback_encoding=c.get("fallback_encoding") or None)
        return _core.IrcConfig(
            conn=conn, name=c.get("name") or None,
            autojoin=[a for a in c.get("autojoin", []) if a.strip()],
            show_motd=settings.get("show_motd", True) if settings else True,
            highlight_words=[w for w in (settings.get("highlight_words", []) if settings else []) if w],
            version=VERSION)

    def _on_setting(self, key, value):
        if key in ("show_motd", "highlight_words"):
            self.core.set_config(self._config())

    # ------------------------------------------------------------ helpers
    @property
    def connected(self):
        return self.core.is_connected()

    @property
    def registered(self):
        return self.core.is_registered()

    @property
    def caps(self):
        return set(self.core.caps())

    def info(self, text, buf=None, kind=model.INFO, nick=""):
        (buf or self.net.server).add(Line(kind, nick, text))

    def _buffer(self, core_id):
        """The mirror's buffer for a core buffer id, made now if its event is still on its way."""
        info = core_session.session().buffer(core_id)
        return core_session.mirror().ensure(info) if info else None

    def _id(self, buf):
        return getattr(buf, "core_id", None)

    # ------------------------------------------------------------ the core
    def connect(self):
        self.core.set_config(self._config())
        self.core.connect()

    def disconnect(self, reason=None, reconnect=False):
        self.core.disconnect(reason, reconnect)

    def remove(self):
        """Gone for good (the network was removed)."""
        if self.app is not None and self._on_setting in self.app.settings.listeners:
            self.app.settings.listeners.remove(self._on_setting)
        self.core.remove()

    def send(self, line):
        """Queued with flood control (bursts of 6, then one line every 0.6 s)."""
        self.core.send(line)

    def send_now(self, line):
        self.core.send_now(line)

    def on_welcome(self):
        """Logged in: the user's own commands ("perform")."""
        for cmd in self.cfg.get("perform", []):
            if cmd.strip():
                self.input(self.net.server, cmd.strip())

    def open(self, b):
        """The user looks at b (notices from people go there when they have no query)."""
        self.core.set_active(self._id(b))

    def close_buffer(self, b):
        """Leave the channel, or forget the query."""
        if self._id(b) is not None:
            self.core.close(self._id(b), None)
        if b.network.buffer(b.name) is b:
            b.network.remove_buffer(b)

    def clear_buffer(self, b):
        if self._id(b) is not None:
            core_session.session().clear(self._id(b))

    def lookup_host(self, nick):
        """Find out nick's user@host without a word in any window (USERHOST, reply 302)."""
        self.core.lookup_host(nick)

    def request_bans(self, buf):
        if self._id(buf) is not None:
            self.core.request_bans(self._id(buf))

    def set_topic(self, buf, text):
        self.send(build("TOPIC", buf.name, text))

    def say(self, buf, text, action=False):
        if self._id(buf) is not None:
            self.core.say(self._id(buf), text, action)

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
            b = self._buffer(self.core.join(chan, args[1] if len(args) > 1 else None))
            if self.app and b:
                self.app.want_open(n, b.name)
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
                self.core.message(target, body, False)
        elif cmd in ("query", "q") and args:
            qid = self.core.open_query(args[0])
            b = self._buffer(qid)
            if self.app and b:
                self.app.want_open(n, b.name)
            if len(args) > 1:
                self.core.say(qid, rest.split(" ", 1)[1], False)
        elif cmd == "notice" and len(args) >= 2:
            self.send(build("NOTICE", args[0], rest.split(" ", 1)[1]))
            buf.add(Line(model.NOTICE, n.nick, f"→ {args[0]}: {rest.split(' ', 1)[1]}", True))
        elif cmd == "nick" and args:
            self.send(build("NICK", args[0]))
            if not self.registered:
                self.cfg["nick"] = args[0]
                self.core.set_config(self._config())
        elif cmd == "topic":
            if args and n.is_channel(args[0]):
                chan, t = args[0], rest[len(args[0]):].strip()
            else:
                chan, t = buf.name, rest
            self.send(build("TOPIC", chan, t) if t else build("TOPIC", chan))
        elif cmd in ("quote", "raw"):
            self.send(rest)
        elif cmd in ("whois", "whowas") and args:
            self.core.whois(args[-1], self._id(buf), cmd == "whowas")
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
            if self.connected:
                self.disconnect("Reconnecting", reconnect=False)
            self.connect()
        elif cmd in ("close", "wc"):
            if self.app:
                self.app.close_buffer(buf)
        elif cmd == "clear":
            if self.app:
                self.app.clear_buffer(buf)
            else:
                buf.clear()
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
