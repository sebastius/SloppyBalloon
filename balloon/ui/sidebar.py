"""The list of networks and their buffers, and the member list."""
from gi.repository import Adw, Gdk, Gio, GLib, Graphene, Gtk, Pango

from ..i18n import _
from ..model import Buffer
from .themes import TEXT_THEMES, nick_color


class BufferRow(Gtk.ListBoxRow):
    def __init__(self, sidebar, buf):
        super().__init__()
        self.sidebar = sidebar
        self.buf = buf
        box = Gtk.Box(spacing=8, margin_top=6, margin_bottom=6, margin_start=6, margin_end=6)
        self.expander = None
        if buf.kind == Buffer.SERVER:
            icon = "network-server-symbolic"
            self.expander = Gtk.Button(valign=Gtk.Align.CENTER)
            self.expander.add_css_class("flat")
            self.expander.add_css_class("balloon-row-button")
            self.expander.connect("clicked", lambda b: sidebar.toggle_collapsed(buf.network))
            box.append(self.expander)
        elif buf.kind == Buffer.CHANNEL:
            icon = "balloon-channel-symbolic"
        else:
            icon = "avatar-default-symbolic"
        self.icon = Gtk.Image.new_from_icon_name(icon)
        box.append(self.icon)
        self.label = Gtk.Label(xalign=0, hexpand=True, ellipsize=Pango.EllipsizeMode.END)
        box.append(self.label)
        self.mute_icon = Gtk.Image.new_from_icon_name("notifications-disabled-symbolic")
        self.mute_icon.add_css_class("dim-label")
        self.mute_icon.set_tooltip_text(_("Muted"))
        box.append(self.mute_icon)
        self.badge = Gtk.Label()
        self.badge.add_css_class("balloon-badge")
        box.append(self.badge)
        if buf.kind != Buffer.SERVER:
            close = Gtk.Button(icon_name="window-close-symbolic", valign=Gtk.Align.CENTER,
                               tooltip_text=_("Leave and close") if buf.kind == Buffer.CHANNEL else _("Close"))
            close.add_css_class("flat")
            close.add_css_class("circular")
            close.add_css_class("balloon-row-button")
            close.add_css_class("balloon-close")
            close.connect("clicked", lambda b: sidebar.app.close_buffer(buf))
            box.append(close)
        self.set_child(box)
        if buf.kind == Buffer.SERVER:
            self.add_css_class("balloon-network-row")
        else:
            box.set_margin_start(30)
        self.update()

    def update(self):
        b = self.buf
        name = b.label
        self.label.set_text(name)
        dim = (b.kind == Buffer.CHANNEL and not b.joined) or (b.kind == Buffer.SERVER and not b.network.connected)
        self.label.set_opacity(0.55 if dim else 1.0)
        muted = self.sidebar.app.is_muted(b)
        self.mute_icon.set_visible(muted)
        unread, highlights = (0 if muted else b.unread), b.highlights
        if b.kind == Buffer.SERVER:
            self.label.add_css_class("heading")
            self.set_tooltip_text(b.network.status or "")
            collapsed = self.sidebar.is_collapsed(b.network)
            self.expander.set_icon_name("pan-end-symbolic" if collapsed else "pan-down-symbolic")
            self.expander.set_tooltip_text(_("Expand") if collapsed else _("Collapse"))
            if collapsed:   # the hidden channels' counts show on the network
                for c in b.network.buffers.values():
                    if c is not b:
                        unread += 0 if self.sidebar.app.is_muted(c) else c.unread
                        highlights += c.highlights
        n = highlights or unread
        self.badge.set_visible(n > 0)
        self.badge.set_text(str(n) if n < 1000 else "999+")
        if highlights:
            self.badge.add_css_class("highlight")
        else:
            self.badge.remove_css_class("highlight")
        if unread and not highlights:
            self.label.add_css_class("balloon-unread")
        else:
            self.label.remove_css_class("balloon-unread")


class Sidebar(Gtk.Box):
    def __init__(self, win):
        super().__init__(vexpand=True)
        self.win = win
        self.app = win.app
        sw = Gtk.ScrolledWindow(hscrollbar_policy=Gtk.PolicyType.NEVER, vexpand=True, hexpand=True)
        self.list = Gtk.ListBox(selection_mode=Gtk.SelectionMode.SINGLE)
        self.list.add_css_class("navigation-sidebar")
        self.list.connect("row-selected", self._on_selected)
        sw.set_child(self.list)
        self.append(sw)
        self.rows = {}
        self.hooks = {}
        self._rebuild_id = 0
        self.app.session.connect("network-added", lambda s, n: self._watch_net(n))
        self.app.session.connect("network-removed", lambda s, n: self.rebuild_soon())
        for n in self.app.session.networks:
            self._watch_net(n)
        click = Gtk.GestureClick(button=3)
        click.connect("pressed", self._on_menu)
        self.list.add_controller(click)
        self._selecting = False

    def _watch_net(self, net):
        net.connect("buffer-added", lambda n, b: (self._watch_buf(b), self.rebuild_soon()))
        net.connect("buffer-removed", lambda n, b: self.rebuild_soon())
        net.connect("state", lambda n: self._update(n.server))
        for b in net.buffers.values():
            self._watch_buf(b)
        self.rebuild_soon()

    def _watch_buf(self, b):
        b.connect("state", lambda bb: self._update(bb))

    def _update(self, b):
        r = self.rows.get(id(b))
        if r:
            r.update()
        if b.kind != Buffer.SERVER and self.is_collapsed(b.network):
            r = self.rows.get(id(b.network.server))
            if r:
                r.update()

    # ---- collapsing a network with its channels
    def _collapsed(self):
        return self.app.settings.get("collapsed_networks") or []

    def is_collapsed(self, net):
        return net.name.lower() in self._collapsed()

    def toggle_collapsed(self, net):
        c = [n for n in self._collapsed() if n != net.name.lower()]
        if not self.is_collapsed(net):
            c.append(net.name.lower())
        self.app.settings.set("collapsed_networks", c)
        self.rebuild()

    def rebuild_soon(self):
        if not self._rebuild_id:
            self._rebuild_id = GLib.idle_add(self.rebuild)

    def rebuild(self):
        if self._rebuild_id:
            GLib.source_remove(self._rebuild_id)
        self._rebuild_id = 0
        self._selecting = True
        cur = self.win.buffer
        self.list.remove_all()
        self.rows = {}
        for net in self.app.session.networks:
            collapsed = self.is_collapsed(net)
            for b in net.ordered():
                if collapsed and b is not net.server and b is not cur:
                    continue
                r = BufferRow(self, b)
                self.rows[id(b)] = r
                self.list.append(r)
        if cur is not None and id(cur) in self.rows:
            self.list.select_row(self.rows[id(cur)])
        self._selecting = False
        return False

    def select(self, b):
        if id(b) not in self.rows:   # a channel of a collapsed network
            self.rebuild()
        r = self.rows.get(id(b))
        if r and self.list.get_selected_row() is not r:
            self._selecting = True
            self.list.select_row(r)
            self._selecting = False

    def _on_selected(self, lb, row):
        if row and not self._selecting:
            self.win.show_buffer(row.buf)

    def _on_menu(self, gesture, n, x, y):
        row = self.list.get_row_at_y(int(y))
        if not row:
            return
        b = row.buf
        # the popover hangs on this box, not on the list: a list box takes every child for a row
        menu = Gtk.PopoverMenu.new_from_model(self.win.buffer_menu_model(b))
        menu.set_parent(self)
        ok, pt = self.list.compute_point(self, Graphene.Point().init(x, y))
        rect = Gdk.Rectangle()
        rect.x, rect.y = (int(pt.x), int(pt.y)) if ok else (int(x), int(y))
        rect.width = rect.height = 1
        menu.set_pointing_to(rect)
        menu.set_has_arrow(False)
        menu.connect("closed", lambda m: GLib.idle_add(lambda: (m.unparent(), False)[1]))
        self.win.menu_buffer = b
        menu.popup()


PREFIX_TIP = {"~": "founder", "&": "admin", "@": "operator", "%": "half-operator", "+": "voice"}


def prefix_label(prefix, isup):
    """The member's highest prefix (@, +, ...), as IRC clients show it."""
    top = ""
    if prefix:
        chars = isup.prefix_chars if isup else "@+"
        top = min(prefix, key=lambda c: chars.find(c) if c in chars else 99)
    lab = Gtk.Label(label=top or " ", width_chars=1, xalign=1)
    lab.add_css_class("balloon-prefix")
    if top:
        if top in PREFIX_TIP:
            lab.set_tooltip_text(_(PREFIX_TIP[top]))
    return lab


class MemberList(Gtk.Box):
    def __init__(self, win):
        super().__init__(orientation=Gtk.Orientation.VERTICAL)
        self.win = win
        self.app = win.app
        self.add_css_class("balloon-members")
        self.search = Gtk.SearchEntry(placeholder_text=_("Filter"), margin_start=8, margin_end=8, margin_top=8,
                                      margin_bottom=4)
        self.search.connect("search-changed", lambda e: self.list.invalidate_filter())
        self.append(self.search)
        self.count = Gtk.Label(xalign=0, margin_start=12, margin_bottom=4)
        self.count.add_css_class("dim-label")
        self.count.add_css_class("caption")
        self.append(self.count)
        sw = Gtk.ScrolledWindow(hscrollbar_policy=Gtk.PolicyType.NEVER, vexpand=True)
        self.list = Gtk.ListBox(selection_mode=Gtk.SelectionMode.NONE)
        self.list.add_css_class("navigation-sidebar")
        self.list.set_filter_func(self._filter)
        self.list.connect("row-activated", self._on_activate)
        sw.set_child(self.list)
        self.append(sw)
        click = Gtk.GestureClick(button=3)
        click.connect("pressed", self._on_menu)
        self.list.add_controller(click)
        self.actions = Gio.SimpleActionGroup()
        for name, fn in (("query", lambda n: self.app.open_query(self.buf.network, n)),
                         ("whois", lambda n: self._do(f"/whois {n}")),
                         ("op", lambda n: self._do(f"/op {n}")), ("deop", lambda n: self._do(f"/deop {n}")),
                         ("voice", lambda n: self._do(f"/voice {n}")),
                         ("devoice", lambda n: self._do(f"/devoice {n}")),
                         ("kick", lambda n: self._kickban(n, True, False)),
                         ("ban", lambda n: self._kickban(n, False, True)),
                         ("kickban", lambda n: self._kickban(n, True, True))):
            a = Gio.SimpleAction.new(name, GLib.VariantType.new("s"))
            a.connect("activate", lambda a, p, fn=fn: self.buf and fn(p.get_string()))
            self.actions.add_action(a)
        self.insert_action_group("member", self.actions)
        self.buf = None
        self.hid = None
        self._id = 0

    def set_buffer(self, b):
        if self.buf is not None and self.hid:
            self.buf.disconnect(self.hid)
        self.buf = b
        self.hid = b.connect("members", lambda bb: self.refresh_soon()) if b else None
        self.refresh()

    def refresh_soon(self):
        if not self._id:
            self._id = GLib.timeout_add(150, self.refresh)

    def refresh(self):
        self._id = 0
        self.list.remove_all()
        b = self.buf
        if not b:
            return False
        members = b.sorted_members()
        self.count.set_text(_("{n} people").format(n=len(members)) if len(members) != 1 else _("1 person"))
        th = TEXT_THEMES.get(self.app.settings.get("text_theme"), TEXT_THEMES["adwaita"])
        dark = Adw.StyleManager.get_default().get_dark()
        for m in members[:3000]:
            row = Gtk.ListBoxRow()
            row.nick = m.nick
            box = Gtk.Box(spacing=2, margin_start=4, margin_end=4, margin_top=3, margin_bottom=3)
            pre = prefix_label(m.prefix, b.network.isupport)
            box.append(pre)
            lab = Gtk.Label(label=m.nick, xalign=0, hexpand=True, ellipsize=Pango.EllipsizeMode.END)
            if self.app.settings.get("nick_colors") and not b.network.is_self(m.nick):
                color = nick_color(m.nick, th, dark if not th["bg"] else False)
                lab.set_markup(f'<span foreground="{color}">{GLib.markup_escape_text(m.nick)}</span>')
                pre.set_markup(f'<span foreground="{color}">{GLib.markup_escape_text(pre.get_text())}</span>')
            if m.away:
                lab.set_opacity(0.5)
                pre.set_opacity(0.5)
            box.append(lab)
            row.set_child(box)
            row.set_tooltip_text(m.nick + (f"\n{m.host}" if m.host else "") +
                                 (f"\n{_('account')}: {m.account}" if m.account else "") +
                                 (f"\n{_('away')}" if m.away else "") +
                                 f"\n{_('drawn as')} {self.app.cast.look_for(m.nick).capitalize()}")
            self.list.append(row)
        return False

    def _filter(self, row):
        q = self.search.get_text().lower()
        return not q or q in row.nick.lower()

    def _do(self, command):
        if self.buf:
            self.app.send_input(self.buf, command)

    def _kickban(self, nick, kick, ban):
        from .bans import KickBan
        KickBan(self.app, self.buf, nick, kick, ban).present(self.win)

    def member_menu(self, nick):
        """What you can do to someone: talk, whois; and as an operator op, voice, kick, ban."""
        b = self.buf
        net, isup = b.network, b.network.isupport
        target = GLib.Variant("s", nick)
        m = Gio.Menu()

        def item(menu, label, action):
            it = Gio.MenuItem.new(label, None)
            it.set_action_and_target_value("member." + action, target)
            menu.append_item(it)
        talk = Gio.Menu()
        if not net.is_self(nick):
            item(talk, _("Private message"), "query")
        item(talk, _("Who is this? (whois)"), "whois")
        m.append_section(nick, talk)
        me = b.members.get(net.lower(net.nick or ""))
        chars = isup.prefix_chars if isup else "@+"
        op_rank = chars.find("%") if "%" in chars else chars.find("@")
        if me and isup and isup.rank(me.prefix) <= op_rank:   # half-op or better
            them = b.members.get(net.lower(nick))
            mode = Gio.Menu()
            has = them.prefix if them else ""
            item(mode, _("Take operator") if "@" in has else _("Make operator"), "deop" if "@" in has else "op")
            item(mode, _("Take voice") if "+" in has else _("Give voice"), "devoice" if "+" in has else "voice")
            m.append_section(None, mode)
            if not net.is_self(nick):
                out = Gio.Menu()
                item(out, _("Kick…"), "kick")
                item(out, _("Ban…"), "ban")
                item(out, _("Kick and ban…"), "kickban")
                m.append_section(None, out)
        return m

    def _on_menu(self, gesture, n, x, y):
        row = self.list.get_row_at_y(int(y))
        if not row or not self.buf:
            return
        menu = Gtk.PopoverMenu.new_from_model(self.member_menu(row.nick))
        menu.set_parent(self)   # on this box, not the list: a list box takes every child for a row
        ok, pt = self.list.compute_point(self, Graphene.Point().init(x, y))
        rect = Gdk.Rectangle()
        rect.x, rect.y = (int(pt.x), int(pt.y)) if ok else (int(x), int(y))
        rect.width = rect.height = 1
        menu.set_pointing_to(rect)
        menu.set_has_arrow(False)
        menu.connect("closed", lambda m: GLib.idle_add(lambda: (m.unparent(), False)[1]))
        menu.popup()

    def _on_activate(self, lb, row):
        if self.buf:
            self.app.open_query(self.buf.network, row.nick)
