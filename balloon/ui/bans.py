"""A channel's ban list: see who is banned, lift bans, add one."""
import time

from gi.repository import Adw, GLib, Gtk

from ..i18n import _
from ..irc import protocol


class BanList(Adw.Dialog):
    def __init__(self, app, buf):
        super().__init__(title=_("Bans in {channel}").format(channel=buf.name), content_width=520,
                         content_height=520)
        self.app, self.buf = app, buf
        self.hid = buf.connect("bans", lambda b: self.fill())

        head = Adw.HeaderBar()
        refresh = Gtk.Button(icon_name="view-refresh-symbolic", tooltip_text=_("Ask the server again"))
        refresh.connect("clicked", lambda b: self.load())
        head.pack_start(refresh)

        self.list = Gtk.ListBox(selection_mode=Gtk.SelectionMode.NONE, valign=Gtk.Align.START)
        self.list.add_css_class("boxed-list")
        self.status = Adw.StatusPage(icon_name="security-high-symbolic")
        self.status.add_css_class("compact")
        self.add_row = Adw.EntryRow(title=_("Ban a mask (nick!user@host, * for any part)"),
                                    show_apply_button=True)
        self.add_row.connect("apply", self._on_add)
        add_list = Gtk.ListBox(selection_mode=Gtk.SelectionMode.NONE)
        add_list.add_css_class("boxed-list")
        add_list.append(self.add_row)

        self.stack = Gtk.Stack(vexpand=True)
        self.stack.add_named(self.status, "status")
        self.stack.add_named(self.list, "list")
        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=18, margin_start=12, margin_end=12,
                      margin_top=12, margin_bottom=12)
        box.append(self.stack)
        box.append(add_list)
        clamp = Adw.Clamp(child=box, maximum_size=600)
        sw = Gtk.ScrolledWindow(hscrollbar_policy=Gtk.PolicyType.NEVER, child=clamp, vexpand=True)
        tv = Adw.ToolbarView(content=sw)
        tv.add_top_bar(head)
        self.toasts = Adw.ToastOverlay(child=tv)
        self.set_child(self.toasts)
        self.connect("closed", lambda d: self.buf.disconnect(self.hid))
        self.load()

    def load(self):
        self.list.remove_all()
        self.status.set_title(_("Asking the server…"))
        self.status.set_description(None)
        self.stack.set_visible_child_name("status")
        if not self.buf.network.connected:
            self.status.set_title(_("Not connected"))
            return
        self.buf.network.backend.request_bans(self.buf)

    def fill(self):
        self.list.remove_all()
        bans = self.buf.bans or []
        if not bans:
            self.status.set_title(_("Nobody is banned"))
            self.status.set_description(None)
            self.stack.set_visible_child_name("status")
            return
        for mask, by, when in bans:
            row = Adw.ActionRow(title=GLib.markup_escape_text(mask), title_selectable=True)
            sub = []
            if by:
                sub.append(_("by {nick}").format(nick=by.split("!")[0]))
            if when:
                sub.append(time.strftime("%Y-%m-%d %H:%M", time.localtime(when)))
            row.set_subtitle(GLib.markup_escape_text(", ".join(sub)))
            rm = Gtk.Button(icon_name="user-trash-symbolic", tooltip_text=_("Lift this ban"),
                            valign=Gtk.Align.CENTER)
            rm.add_css_class("flat")
            rm.connect("clicked", lambda b, mask=mask, row=row: self._lift(mask, row))
            row.add_suffix(rm)
            self.list.append(row)
        self.stack.set_visible_child_name("list")

    def _lift(self, mask, row):
        self.app.send_input(self.buf, f"/mode -b {mask}")
        self.list.remove(row)
        if self.buf.bans:
            self.buf.bans = [x for x in self.buf.bans if x[0] != mask]
        if not self.buf.bans:
            self.fill()
        self.toasts.add_toast(Adw.Toast(title=_("Ban on {mask} lifted").format(mask=mask), timeout=3))

    def _on_add(self, row):
        mask = protocol.strip(row.get_text()).strip()
        if not mask or " " in mask:
            return
        if "!" not in mask and "@" not in mask:
            mask += "!*@*"
        self.app.send_input(self.buf, f"/mode +b {mask}")
        row.set_text("")
        self.toasts.add_toast(Adw.Toast(title=_("{mask} banned").format(mask=mask), timeout=3))
        GLib.timeout_add(1500, lambda: (self.load(), False)[1])
