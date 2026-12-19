"""The Lounge (thelounge.chat, v4) as a backend: The Lounge stays connected to IRC and keeps
the history. The connection to it and what its events do to networks, channels and lines are
the shared core's (core/src/lounge.rs, core/src/lounge_model.rs), mirrored into balloon.model
by balloon.core_session. Here: the account (status, the token, uploads) and the commands.
"""
import json
import sys
import time

from gi.repository import GLib

from . import core_session, model
from .i18n import _
from .irc.protocol import _core
from .model import Line


class LoungeNet:
    """The backend object of one network inside a Lounge account."""
    is_lounge = True

    def __init__(self, account, core_id):
        self.account, self.core_id = account, core_id

    @property
    def app(self):
        return self.account.app

    def _id(self, buf):
        return getattr(buf, "core_id", None)

    def set_muted(self, buf, on):
        """The Lounge keeps muting itself (and shares it with its web page)."""
        if self._id(buf) is not None:
            buf.muted = on
            self.account.core.set_muted(self._id(buf), on)

    def clear_buffer(self, buf):
        if self._id(buf) is not None:
            core_session.session().clear(self._id(buf))

    def lookup_host(self, nick):
        """The Lounge passes no USERHOST reply on: a WHOIS whose answer is kept out of sight."""
        self.account.core.lookup_host(self.core_id, nick)

    def request_bans(self, buf):
        if self._id(buf) is not None:
            self.account.core.request_bans(self._id(buf))

    def set_topic(self, buf, text):
        if text:   # The Lounge's /topic takes the rest of the line as the topic; empty only shows it
            self.input(buf, "/topic " + text)

    def input(self, buf, text):
        """A line typed into buf; what the app is to do (commands.Input)."""
        target = self._id(buf) if self._id(buf) is not None else self._id(buf.network.server)
        return self.account.core.input(target, text) if target is not None else None

    def say(self, buf, text, action=False):
        target = self._id(buf) if self._id(buf) is not None else self._id(buf.network.server)
        if target is not None:
            self.account.core.say(target, text, action)

    def connect(self):
        net = core_session.mirror().nets.get(self.core_id)
        if net:
            self.input(net.server, "/connect")

    def disconnect(self, reason=None, reconnect=False):
        net = core_session.mirror().nets.get(self.core_id)
        if net:
            self.input(net.server, "/disconnect" + (" " + reason if reason else ""))


class _Listener(_core.LoungeListener):
    """The core tells on its own threads: hand it to the GLib main loop, in order."""

    def __init__(self, acct):
        self.acct = acct

    def on_event(self, event):
        GLib.idle_add(self.acct._on_core, event)


class LoungeAccount:
    is_lounge = True

    def __init__(self, session, cfg, app=None):
        self.session = session
        self.cfg = cfg
        self.app = app
        self.error = ""
        # a status network until The Lounge tells us its networks
        self.status_net = None
        self.core = _core.LoungeAccount(core_session.session(), self._core_config(), _Listener(self))
        core_session.mirror().factories.append(self._make_network)

    @property
    def state(self):
        """"on" once The Lounge let us in."""
        return "on" if self.core.is_logged_in() else "idle"

    def nets(self):
        m = core_session.mirror()
        return [m.nets[i] for i in self.core.networks() if i in m.nets]

    def _make_network(self, info):
        """The mirror met a new network: ours? Then its model.Network."""
        if info.id not in self.core.networks():
            return None
        if self.status_net:
            self.session.remove(self.status_net)
            self.status_net = None
        net = model.Network(info.name, LoungeNet(self, info.id))
        net.config_id = self.cfg.get("id")
        net.nick = info.nick
        return net, self.session

    # ------------------------------------------------------------ status
    def _status(self, text, error=False):
        self.error = text if error else ""
        nets = self.nets()
        for n in nets:
            n.set_status(self.state == "on" and self.core.is_online(n.core_id), text)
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
    def takes_uploads(self):
        """The Lounge's own uploader is there (it said so, and we are logged in)."""
        return self.core.takes_uploads()

    def upload(self, name, ctype, data, done):
        """Through The Lounge's own uploader; done(url, error)."""
        from .upload import _Listener
        self.core.upload(name, ctype or "", bytes(data), _Listener(done))

    def _core_config(self):
        c = self.cfg
        return _core.LoungeConfig(url=c.get("url", ""), user=c.get("user", ""),
                                  password=c.get("password") or None, token=c.get("token") or None,
                                  verify_tls=c.get("verify_tls", True))

    def connect(self):
        if not self.core.is_connected():
            self.core.set_config(self._core_config())
        self.core.connect()

    def disconnect(self, reason=None, reconnect=False):
        self.core.disconnect(reconnect)

    def remove(self):
        """Gone for good (the account was removed)."""
        m = core_session.mirror()
        if self._make_network in m.factories:
            m.factories.remove(self._make_network)
        self.core.remove()

    def emit(self, event, data=None):
        self.core.emit(event, None if data is None else json.dumps(data, separators=(",", ":")))

    def open(self, b):
        """The user looks at b: The Lounge marks it read."""
        if getattr(b, "core_id", None) is not None:
            self.core.open(b.core_id)

    def _on_core(self, e):
        E = _core.LoungeEvent
        if isinstance(e, E.TRACE):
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
            self._status(_("Connection to The Lounge lost"), True)
        return False
