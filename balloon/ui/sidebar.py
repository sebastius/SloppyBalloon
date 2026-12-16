"""The list of networks and their buffers, and the member list."""
from gi.repository import Adw, GLib, Gtk, Pango

from ..i18n import _
from ..model import Buffer
from .themes import TEXT_THEMES, nick_color
from .widgets import Portrait


class BufferRow(Gtk.ListBoxRow):
    def __init__(self, buf):
        super().__init__()
        self.buf = buf
        box = Gtk.Box(spacing=8, margin_top=6, margin_bottom=6, margin_start=6, margin_end=6)
        if buf.kind == Buffer.SERVER:
            icon = "network-server-symbolic"
        elif buf.kind == Buffer.CHANNEL:
            icon = "balloon-channel-symbolic"
        else:
            icon = "avatar-default-symbolic"
        self.icon = Gtk.Image.new_from_icon_name(icon)
        box.append(self.icon)
        self.label = Gtk.Label(xalign=0, hexpand=True, ellipsize=Pango.EllipsizeMode.END)
        box.append(self.label)
        self.badge = Gtk.Label()
        self.badge.add_css_class("balloon-badge")
        box.append(self.badge)
        self.set_child(box)
        if buf.kind == Buffer.SERVER:
            self.add_css_class("balloon-network-row")
        else:
            box.set_margin_start(18)
        self.update()

    def update(self):
        b = self.buf
        name = b.label
        self.label.set_text(name)
        dim = (b.kind == Buffer.CHANNEL and not b.joined) or (b.kind == Buffer.SERVER and not b.network.connected)
        self.label.set_opacity(0.55 if dim else 1.0)
        if b.kind == Buffer.SERVER:
            self.label.add_css_class("heading")
            self.set_tooltip_text(b.network.status or "")
        n = b.highlights or b.unread
        self.badge.set_visible(n > 0)
        self.badge.set_text(str(n) if n < 1000 else "999+")
        if b.highlights:
            self.badge.add_css_class("highlight")
        else:
            self.badge.remove_css_class("highlight")
        if b.unread and not b.highlights:
            self.label.add_css_class("balloon-unread")
        else:
            self.label.remove_css_class("balloon-unread")


class Sidebar(Gtk.ScrolledWindow):
    def __init__(self, win):
        super().__init__(hscrollbar_policy=Gtk.PolicyType.NEVER, vexpand=True)
        self.win = win
        self.app = win.app
        self.list = Gtk.ListBox(selection_mode=Gtk.SelectionMode.SINGLE)
        self.list.add_css_class("navigation-sidebar")
        self.list.connect("row-selected", self._on_selected)
        self.set_child(self.list)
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

    def rebuild_soon(self):
        if not self._rebuild_id:
            self._rebuild_id = GLib.idle_add(self.rebuild)

    def rebuild(self):
        self._rebuild_id = 0
        self._selecting = True
        cur = self.win.buffer
        self.list.remove_all()
        self.rows = {}
        for net in self.app.session.networks:
            for b in net.ordered():
                r = BufferRow(b)
                self.rows[id(b)] = r
                self.list.append(r)
        if cur is not None and id(cur) in self.rows:
            self.list.select_row(self.rows[id(cur)])
        self._selecting = False
        return False

    def select(self, b):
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
        menu = Gtk.PopoverMenu.new_from_model(self.win.buffer_menu_model(b))
        menu.set_parent(self.list)
        from gi.repository import Gdk
        rect = Gdk.Rectangle()
        rect.x, rect.y, rect.width, rect.height = int(x), int(y), 1, 1
        menu.set_pointing_to(rect)
        menu.set_has_arrow(False)
        self.win.menu_buffer = b
        menu.popup()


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
        portraits = len(members) <= 300
        for m in members[:3000]:
            row = Gtk.ListBoxRow()
            row.nick = m.nick
            box = Gtk.Box(spacing=8, margin_start=4, margin_end=4, margin_top=1, margin_bottom=1)
            if portraits:
                box.append(Portrait(self.app, self.app.cast.look_for(m.nick), 22))
            pre = Gtk.Label(label=m.prefix[:1] or " ", width_chars=1)
            pre.add_css_class("dim-label")
            box.append(pre)
            lab = Gtk.Label(label=m.nick, xalign=0, hexpand=True, ellipsize=Pango.EllipsizeMode.END)
            if self.app.settings.get("nick_colors") and not b.network.is_self(m.nick):
                color = nick_color(m.nick, th, dark if not th["bg"] else False)
                lab.set_markup(f'<span foreground="{color}">{GLib.markup_escape_text(m.nick)}</span>')
            if m.away:
                lab.set_opacity(0.5)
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

    def _on_activate(self, lb, row):
        if self.buf:
            self.app.open_query(self.buf.network, row.nick)
