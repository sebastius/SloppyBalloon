"""An IRC network for the GTK app. The connection (TLS, IRCv3, SASL, flood control,
reconnecting) and what the server says (channels, members, lines, CTCP, WHOIS) are the shared
core's (core/src/conn.rs, core/src/irc.rs); its model is mirrored into balloon.model by
balloon.core_session. Here: the core's settings (the /commands are the core's too: core/src/irc.rs)."""
from .. import core_session, model
from ..model import Line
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
                r = self.input(self.net.server, cmd.strip())
                if self.app:
                    self.app.on_input(self.net.server, r)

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
        """A line typed into buf: /command or a message; what the app is to do (commands.Input)."""
        if not text or self._id(buf) is None:
            return None
        return self.core.input(self._id(buf), text)
