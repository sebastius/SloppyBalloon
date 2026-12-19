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


def ban_masks(nick, host):
    """Masks to ban someone by, the likeliest first: by host when it is known, else by nick."""
    if not host or "@" not in host:
        return [f"{nick}!*@*"]
    user, _at, h = host.partition("@")
    return [f"*!*@{h}", f"*!{user}@{h}", f"{nick}!*@*", f"{nick}!{user}@{h}"]


class KickBan(Adw.AlertDialog):
    """Kick and/or ban someone: the ban mask can be edited, the kick gets a reason."""

    def __init__(self, app, buf, nick, kick, ban):
        heading = _("Kick and ban {nick}?") if kick and ban else _("Kick {nick}?") if kick else _("Ban {nick}?")
        super().__init__(heading=heading.format(nick=nick))
        self.app, self.buf, self.nick, self.kick, self.ban = app, buf, nick, kick, ban
        group = Adw.PreferencesGroup()
        self.mask = self.reason = None
        self.hid = None
        if ban:
            m = buf.members.get(buf.network.lower(nick))
            host = m.host if m else None
            self.mask = Adw.EntryRow(title=_("Ban mask"), activates_default=True)
            self.pick = Gtk.MenuButton(icon_name="view-more-symbolic", valign=Gtk.Align.CENTER,
                                       tooltip_text=_("Other masks"), visible=False)
            self.pick.add_css_class("flat")
            self.mask.add_suffix(self.pick)
            self._set_masks(host)
            group.add(self.mask)
            lookup = getattr(buf.network.backend, "lookup_host", None)
            if not (host and "@" in host) and lookup and buf.network.connected:
                # not known yet: ask the server quietly, and put the better mask in when it comes
                self.mask.set_title(_("Ban mask (looking up the host…)"))
                self.hid = buf.network.connect("userhost", self._on_userhost)
                lookup(nick)
        if kick:
            self.reason = Adw.EntryRow(title=_("Reason (optional)"), activates_default=True)
            group.add(self.reason)
        self.set_extra_child(group)
        self.ok = "go"
        self.add_response("cancel", _("Cancel"))
        self.add_response(self.ok, _("Kick and ban") if kick and ban else _("Kick") if kick else _("Ban"))
        self.set_response_appearance(self.ok, Adw.ResponseAppearance.DESTRUCTIVE)
        self.set_default_response(self.ok)
        self.set_close_response("cancel")
        self.connect("response", self._on_response)
        self.connect("closed", lambda d: self.hid and self.buf.network.disconnect(self.hid))

    def _set_masks(self, host):
        self.masks = ban_masks(self.nick, host)
        self.mask.set_text(self.masks[0])
        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
        pop = Gtk.Popover(child=box)
        for mk in self.masks:
            b = Gtk.Button(label=mk)
            b.add_css_class("flat")
            b.get_child().set_xalign(0)
            b.connect("clicked", lambda b, mk=mk: (self.mask.set_text(mk), pop.popdown()))
            box.append(b)
        self.pick.set_popover(pop)
        self.pick.set_visible(len(self.masks) > 1)

    def _on_userhost(self, net, nick, host):
        if net.lower(nick) != net.lower(self.nick):
            return
        self.mask.set_title(_("Ban mask"))
        if self.mask.get_text() == self.masks[0]:   # not edited by hand: take the better one
            self._set_masks(host)
        else:
            old = self.mask.get_text()
            self._set_masks(host)
            self.mask.set_text(old)

    def _on_response(self, d, response):
        if response != self.ok:
            return
        if self.ban:
            mask = self.mask.get_text().strip()
            if mask and " " not in mask:
                self.app.send_input(self.buf, f"/mode +b {mask}")
        if self.kick:
            reason = " ".join(self.reason.get_text().split())
            self.app.send_input(self.buf, f"/kick {self.nick}" + (f" {reason}" if reason else ""))
