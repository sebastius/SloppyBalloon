"""The Lounge (thelounge.chat, v4) as a backend: The Lounge stays connected to IRC and keeps
the history. The connection to it and what its events do to networks, channels and lines are
the shared core's (core/src/lounge.rs, core/src/lounge_model.rs), mirrored into balloon.model
by balloon.core_session. Here: the account (status, the token, uploads) and the commands.
"""
import json
import sys
import time

import gi

gi.require_version("Soup", "3.0")
from gi.repository import GLib, Soup  # noqa: E402

from . import core_session, model  # noqa: E402
from .i18n import _  # noqa: E402
from .irc.protocol import _core  # noqa: E402
from .model import Line  # noqa: E402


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
        if text.startswith("/") and not text.startswith("//"):
            cmd, _sp, rest = text[1:].partition(" ")
            cmd = cmd.lower()
            if cmd == "clear":
                if self.app:
                    self.app.clear_buffer(buf)
                else:
                    buf.clear()
                return
            if cmd in ("appear", "appears", "look", "avatar") and self.app:
                self.app.appear(buf, rest)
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
        target = self._id(buf) if self._id(buf) is not None else self._id(buf.network.server)
        if target is not None:
            self.account.core.input(target, text)

    def say(self, buf, text, action=False):
        self.input(buf, ("/me " if action else "") + text.replace("\n", " "))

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
        self.soup = Soup.Session()      # for uploads
        self.soup.set_user_agent("Sloppy Balloon")
        self.error = ""
        # a status network until The Lounge tells us its networks
        self.status_net = None
        # file uploads, if the server has them turned on (its "configuration")
        self.upload_enabled = False
        self.upload_max = 0             # bytes; 0: no limit
        self.uploads = []               # waiting for a token: (name, ctype, data, done)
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
            self._status(_("Connection to The Lounge lost"), True)
        return False

    def on_event(self, ev, d):
        """The Lounge's events that are about the account, not the model."""
        if ev == "configuration" and isinstance(d, dict):
            self.upload_enabled = bool(d.get("fileUpload"))
            m = d.get("fileUploadMaxFileSize")
            self.upload_max = int(m) if isinstance(m, (int, float)) and 0 < m < float("inf") else 0
        elif ev == "upload:auth" and isinstance(d, str) and self.uploads:
            from .upload import lounge_post
            name, ctype, data, done, tid = self.uploads.pop(0)
            GLib.source_remove(tid)
            lounge_post(self, d, name, ctype, data, done)
