"""Who is someone: the WHOIS answer, as a card."""
import time

from gi.repository import Adw, GLib, Gtk

from ..i18n import _
from ..irc import protocol


def _duration(s):
    s = int(s)
    d, h, m = s // 86400, s % 86400 // 3600, s % 3600 // 60
    if d:
        return _("{d} d {h} h").format(d=d, h=h)
    if h:
        return _("{h} h {m} min").format(h=h, m=m)
    if m:
        return _("{m} min").format(m=m)
    return _("{s} s").format(s=s)


class WhoisDialog(Adw.Dialog):
    def __init__(self, app, net, info):
        nick = info.get("nick", "?")
        super().__init__(title=nick, content_width=460)
        self.app, self.net, self.nick = app, net, nick
        page = Adw.PreferencesPage()
        group = Adw.PreferencesGroup()
        page.add(group)

        def row(title, value):
            if value in (None, "", False):
                return
            r = Adw.ActionRow(title=title, subtitle=GLib.markup_escape_text(protocol.strip(str(value))),
                              subtitle_selectable=True)
            r.add_css_class("property")
            group.add(r)

        if info.get("whowas"):
            group.set_description(_("Not online now; this is who last had the name"))
        row(_("Name"), info.get("real_name"))
        if info.get("ident") and info.get("hostname"):
            row(_("Address"), f"{nick}!{info['ident']}@{info['hostname']}")
        row(_("Real address"), info.get("actual_host") or " ".join(
            x for x in (info.get("actual_hostname"), info.get("actual_ip")) if x))
        row(_("Logged in as"), info.get("account"))
        row(_("Away"), info.get("away"))
        row(_("Channels"), info.get("channels"))
        srv = info.get("server")
        row(_("Server"), f"{srv} ({info['server_info']})" if srv and info.get("server_info") else srv)
        if info.get("secure"):
            row(_("Connection"), _("Secure (TLS)"))
        row(_("Operator"), _("IRC operator") if info.get("operator") else None)
        if isinstance(info.get("idle"), int):
            row(_("Idle"), _duration(info["idle"]) if info["idle"] < 10 ** 9 else None)
        logon = info.get("logon")
        if isinstance(logon, int) and logon > 0:
            logon = logon // 1000 if logon > 10 ** 11 else logon   # The Lounge gives milliseconds
            row(_("Online since"), time.strftime("%Y-%m-%d %H:%M", time.localtime(logon)))

        head = Adw.HeaderBar()
        if not net.is_self(nick) and not info.get("whowas"):
            talk = Gtk.Button(label=_("Private message"))
            talk.add_css_class("suggested-action")
            talk.connect("clicked", lambda b: (self.close(), self.app.open_query(self.net, self.nick)))
            head.pack_start(talk)
        tv = Adw.ToolbarView(content=page)
        tv.add_top_bar(head)
        self.set_child(tv)
