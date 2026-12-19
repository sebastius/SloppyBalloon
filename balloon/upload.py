"""Uploading a file and getting a link to it: The Lounge's own uploader for its networks,
else a public file host the user picked (catbox.moe or its temporary Litterbox)."""
from gi.repository import GLib

from .i18n import _
from .irc.protocol import _core

# the file hosts the core knows, by name
HOSTS = {
    "catbox": ("catbox.moe",),
    "litterbox": ("Litterbox",),
}
LITTERBOX_TIMES = ("1h", "12h", "24h", "72h")


def host_description(key, time="24h"):
    if key == "litterbox":
        return _("Litterbox (litterbox.catbox.moe): removed after {t}").format(t=time)
    return _("catbox.moe: kept until nobody opened it for two years")


def destination(app, buf):
    """Where a file for this buffer goes: ('lounge', account) or ('host', key)."""
    be = app.backend_of(buf.network) if buf else None
    acct = be if hasattr(be, "takes_uploads") else getattr(be, "account", None)
    if acct is not None and acct.takes_uploads():
        return "lounge", acct
    return "host", app.settings.get("upload_host") or "catbox"


def destination_label(app, buf):
    kind, what = destination(app, buf)
    if kind == "lounge":
        return _("your The Lounge server")
    return HOSTS.get(what, HOSTS["catbox"])[0]


class _Listener(_core.UploadListener):
    def __init__(self, done):
        self.done = done

    def on_upload(self, result):
        GLib.idle_add(lambda: (_report(result, self.done), False)[1])


def _report(r, done):
    """done(url, error) for the core's UploadResult."""
    R = _core.UploadResult
    if isinstance(r, R.DONE):
        done(r.url, None)
    elif isinstance(r, R.NOT_NOW):
        done(None, _("The Lounge does not take uploads right now"))
    elif isinstance(r, R.TOO_LARGE):
        done(None, _("The file is larger than The Lounge allows ({mb:.1f} MB)").format(mb=r.max / 1048576))
    elif isinstance(r, R.NO_ANSWER):
        done(None, _("The Lounge did not answer"))
    elif r.message:
        done(None, r.message)
    elif r.status:
        done(None, _("the server answered {code}").format(code=r.status))
    else:
        done(None, _("the server could not be reached"))


def upload(app, buf, name, ctype, data, done):
    """done(url, error): exactly one of them is set."""
    kind, what = destination(app, buf)
    if kind == "lounge":
        what.upload(name, ctype, data, done)
        return
    _core.upload_to_host(what if what in HOSTS else "catbox", app.settings.get("litterbox_time") or "24h",
                         name, ctype or "", bytes(data), _Listener(done))
