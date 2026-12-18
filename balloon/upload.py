"""Uploading a file and getting a link to it: The Lounge's own uploader for its networks,
else a public file host the user picked (catbox.moe or its temporary Litterbox)."""
import json
from urllib.parse import urljoin

import gi

gi.require_version("Soup", "3.0")
from gi.repository import GLib, Soup  # noqa: E402

from .i18n import _  # noqa: E402

# name, where the file goes, how long it stays
HOSTS = {
    "catbox": ("catbox.moe", "https://catbox.moe/user/api.php"),
    "litterbox": ("Litterbox", "https://litterbox.catbox.moe/resources/internals/api.php"),
}
LITTERBOX_TIMES = ("1h", "12h", "24h", "72h")


def host_description(key, time="24h"):
    if key == "litterbox":
        return _("Litterbox (litterbox.catbox.moe): removed after {t}").format(t=time)
    return _("catbox.moe: kept until nobody opened it for two years")


def destination(app, buf):
    """Where a file for this buffer goes: ('lounge', account) or ('host', key)."""
    be = app.backend_of(buf.network) if buf else None
    acct = be if hasattr(be, "upload_enabled") else getattr(be, "account", None)
    if acct is not None and getattr(acct, "upload_enabled", False):
        return "lounge", acct
    return "host", app.settings.get("upload_host") or "catbox"


def destination_label(app, buf):
    kind, what = destination(app, buf)
    if kind == "lounge":
        return _("your The Lounge server")
    return HOSTS.get(what, HOSTS["catbox"])[0]


def upload(app, buf, name, ctype, data, done):
    """done(url, error): exactly one of them is set."""
    kind, what = destination(app, buf)
    if kind == "lounge":
        what.upload(name, ctype, data, done)
        return
    key = what if what in HOSTS else "catbox"
    mp = Soup.Multipart.new("multipart/form-data")
    mp.append_form_string("reqtype", "fileupload")
    if key == "litterbox":
        t = app.settings.get("litterbox_time")
        mp.append_form_string("time", t if t in LITTERBOX_TIMES else "24h")
    mp.append_form_file("fileToUpload", name, ctype or "application/octet-stream", GLib.Bytes.new(data))
    msg = Soup.Message.new_from_multipart(HOSTS[key][1], mp)
    session = Soup.Session(timeout=300, user_agent="Sloppy Balloon")

    def finished(s, res):
        try:
            body = s.send_and_read_finish(res).get_data().decode("utf-8", "replace").strip()
        except GLib.Error as e:
            done(None, e.message)
            return
        if msg.get_status() == 200 and body.startswith("https://"):
            done(body.split()[0], None)
        else:
            done(None, body[:200] or _("the server answered {code}").format(code=msg.get_status()))
    session.send_and_read_async(msg, GLib.PRIORITY_DEFAULT, None, finished)
    app._upload_sessions = getattr(app, "_upload_sessions", set()) | {session}


def lounge_post(acct, token, name, ctype, data, done):
    """The second half of a Lounge upload: POST the file with the token it gave us."""
    base = acct.http_base()
    mp = Soup.Multipart.new("multipart/form-data")
    mp.append_form_file("file", name, ctype or "application/octet-stream", GLib.Bytes.new(data))
    msg = Soup.Message.new_from_multipart(urljoin(base, "uploads/new/" + token), mp)
    if not acct.cfg.get("verify_tls", True):
        msg.connect("accept-certificate", lambda *a: True)

    def finished(s, res):
        try:
            body = s.send_and_read_finish(res).get_data().decode("utf-8", "replace")
        except GLib.Error as e:
            done(None, e.message)
            return
        try:
            j = json.loads(body)
        except ValueError:
            j = {}
        if msg.get_status() == 200 and j.get("url"):
            done(urljoin(base, j["url"]), None)
        else:
            done(None, j.get("error") or _("the server answered {code}").format(code=msg.get_status()))
    acct.soup.send_and_read_async(msg, GLib.PRIORITY_DEFAULT, None, finished)
