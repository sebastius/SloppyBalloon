"""The main window."""
from gi.repository import Adw, Gdk, Gio, GLib, GObject, Graphene, Gtk, Pango

from ..i18n import _
from ..irc import protocol
from ..model import Buffer
from .comicview import ComicView
from .sidebar import MemberList, Sidebar
from .textview import ChatText
from .themes import TEXT_THEMES, nick_color
from .widgets import CharacterPicker, InputLine, Portrait


class BufferPage(Gtk.Stack):
    """A buffer's two views, comic and text."""

    def __init__(self, app, buf):
        super().__init__(transition_type=Gtk.StackTransitionType.CROSSFADE, vexpand=True, hexpand=True)
        self.buf = buf
        self.text = ChatText(app, buf)
        self.add_named(self.text, "text")
        self.comic = None
        if buf.kind != Buffer.SERVER:
            self.comic = ComicView(app, buf)
            self.add_named(self.comic, "comic")

    def show(self, view):
        if view == "comic" and self.comic:
            self.set_visible_child_name("comic")
        else:
            self.set_visible_child_name("text")

    def current(self):
        return self.comic if self.get_visible_child_name() == "comic" else self.text

    def go_to(self, line):
        """Show this line: its panel in the comic, else the line itself."""
        seq = (line.extra or {}).get("panel")
        if self.get_visible_child_name() == "comic" and seq is not None and self.comic.show_panel(seq):
            return
        self.text.show_line(line)


MAX_UPLOAD = 200 * 1024 * 1024
TEXT_SIZE = 11   # pt: 100% in the zoom of the text view


def _mention_time(t):
    import time
    lt, now = time.localtime(t), time.localtime()
    if lt[:3] == now[:3]:
        return time.strftime("%H:%M", lt)
    return time.strftime("%d-%m %H:%M", lt)


class Window(Adw.ApplicationWindow):
    def __init__(self, app):
        super().__init__(application=app, title="Sloppy Balloon")
        self.app = app
        self.buffer = None
        self.menu_buffer = None
        self.pages = {}
        s = app.settings.get("window") or {}
        self.set_default_size(s.get("width", 1200), s.get("height", 800))
        if s.get("maximized"):
            self.maximize()
        self.set_size_request(360, 360)

        # ---- sidebar
        self.sidebar = Sidebar(self)
        side_tv = Adw.ToolbarView()
        side_hb = Adw.HeaderBar()
        add = Gtk.Button(icon_name="list-add-symbolic", tooltip_text=_("Add a network"),
                         action_name="app.add-network")
        side_hb.pack_start(add)
        menu = Gio.Menu()
        sec = Gio.Menu()
        sec.append(_("Add network…"), "app.add-network")
        sec.append(_("Preferences"), "app.preferences")
        sec.append(_("Keyboard shortcuts"), "win.show-help-overlay")
        sec.append(_("About Sloppy Balloon"), "app.about")
        menu.append_section(None, sec)
        side_hb.pack_end(Gtk.MenuButton(icon_name="open-menu-symbolic", menu_model=menu, primary=True,
                                        tooltip_text=_("Main menu")))
        side_tv.add_top_bar(side_hb)
        side_tv.set_content(self.sidebar)

        # ---- content
        self.title = Adw.WindowTitle(title="Sloppy Balloon")
        hb = Adw.HeaderBar(title_widget=self.title)
        self.view_comic = Gtk.ToggleButton(icon_name="balloon-symbolic", tooltip_text=_("Comic view (Ctrl+E)"))
        self.view_text = Gtk.ToggleButton(icon_name="balloon-text-symbolic", tooltip_text=_("Text view (Ctrl+E)"),
                                          group=self.view_comic)
        self.view_comic.connect("toggled", self._on_view_toggled)
        vbox = Gtk.Box()
        vbox.add_css_class("linked")
        vbox.append(self.view_comic)
        vbox.append(self.view_text)
        self.view_box = vbox
        self.channels_btn = Gtk.ToggleButton(icon_name="sidebar-show-symbolic",
                                             active=app.settings.get("show_channels"),
                                             tooltip_text=_("Networks and channels (F9)"))
        hb.pack_start(self.channels_btn)
        hb.pack_start(vbox)
        self.members_btn = Gtk.ToggleButton(icon_name="system-users-symbolic", tooltip_text=_("People (Ctrl+P)"))
        self.buf_menu = Gtk.MenuButton(icon_name="view-more-symbolic", tooltip_text=_("Channel menu"),
                                       menu_model=Gio.Menu())
        self.buf_menu.connect("notify::active", self._on_buf_menu)
        hb.pack_end(self.buf_menu)
        hb.pack_end(self.members_btn)
        hb.pack_end(self._mentions_button())

        self.banner = Adw.Banner(button_label=_("Connect"))
        self.banner.connect("button-clicked", lambda b: self.buffer and self.app.connect_network(self.buffer.network))
        self.topic_rev = Gtk.Revealer(child=self._topic_area(), transition_type=Gtk.RevealerTransitionType.SLIDE_DOWN)
        self.stack = Gtk.Stack(vexpand=True, hexpand=True)
        self.placeholder = Adw.StatusPage(icon_name="balloon-symbolic", title=_("Welcome to Sloppy Balloon"),
                                          description=_("IRC as a comic strip — or as plain text, whichever you "
                                                        "like. Add an IRC network or your The Lounge account to "
                                                        "start."))
        start = Gtk.Button(label=_("Add network…"), action_name="app.add-network", halign=Gtk.Align.CENTER)
        start.add_css_class("pill")
        start.add_css_class("suggested-action")
        self.placeholder.set_child(start)
        self.stack.add_named(self.placeholder, "empty")

        # input
        self.me_btn = Gtk.MenuButton(tooltip_text=_("Your character"), valign=Gtk.Align.CENTER)
        self.me_btn.add_css_class("flat")
        self.me_portrait = Portrait(app, app.cast.self_look, 28)
        self.me_btn.set_child(self.me_portrait)
        picker = CharacterPicker(app)
        picker.connect("picked", lambda p, name: self.app.set_my_character(name))
        self.me_btn.set_popover(picker)
        self.nick_btn = Gtk.Button(valign=Gtk.Align.CENTER, tooltip_text=_("Change nickname"))
        self.nick_btn.add_css_class("flat")
        self.nick_btn.connect("clicked", self._on_nick_clicked)
        self.entry = InputLine(self)
        send = Gtk.Button(icon_name="mail-send-symbolic", tooltip_text=_("Send"), valign=Gtk.Align.CENTER)
        send.add_css_class("circular")
        send.connect("clicked", lambda b: self.entry.emit("activate"))
        ibox = Gtk.Box(spacing=6, margin_start=8, margin_end=8, margin_top=6, margin_bottom=6)
        attach = Gtk.Button(icon_name="mail-attachment-symbolic", tooltip_text=_("Send a file"),
                            valign=Gtk.Align.CENTER)
        attach.add_css_class("flat")
        attach.connect("clicked", lambda b: self.choose_files())
        ibox.append(self.me_btn)
        ibox.append(self.nick_btn)
        ibox.append(attach)
        ibox.append(self.entry)
        ibox.append(send)
        self.input_box = ibox

        self.members = MemberList(self)
        self.split = Adw.OverlaySplitView(sidebar_position=Gtk.PackType.END, content=self.stack,
                                          min_sidebar_width=180, max_sidebar_width=260,
                                          show_sidebar=app.settings.get("show_members"))
        self.split.set_sidebar(self._resizable(self.split, self.members, "members_width", -1, 140, 420))
        self.members_btn.bind_property("active", self.split, "show-sidebar",
                                       GObject.BindingFlags.BIDIRECTIONAL | GObject.BindingFlags.SYNC_CREATE)
        self.split.connect("notify::show-sidebar", self._on_members_shown)

        # banner and topic span the whole width, above the member list
        main = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
        main.append(self.banner)
        main.append(self.topic_rev)
        main.append(self.split)

        tv = Adw.ToolbarView()
        tv.add_top_bar(hb)
        tv.set_content(main)
        tv.add_bottom_bar(ibox)
        tv.set_bottom_bar_style(Adw.ToolbarStyle.RAISED)
        self.nav = Adw.OverlaySplitView(content=tv, min_sidebar_width=200, max_sidebar_width=280,
                                        show_sidebar=app.settings.get("show_channels"))
        self.nav.set_sidebar(self._resizable(self.nav, side_tv, "channels_width", 1, 160, 480))
        self.channels_btn.bind_property("active", self.nav, "show-sidebar",
                                        GObject.BindingFlags.BIDIRECTIONAL | GObject.BindingFlags.SYNC_CREATE)
        self.nav.connect("notify::show-sidebar", self._on_channels_shown)
        self.toasts = Adw.ToastOverlay(child=self.nav)
        self.set_content(self.toasts)
        drop = Gtk.DropTarget.new(Gdk.FileList, Gdk.DragAction.COPY)
        drop.connect("drop", lambda t, value, x, y: (self.send_files(list(value.get_files())), True)[1])
        tv.add_controller(drop)
        bp = Adw.Breakpoint.new(Adw.BreakpointCondition.parse("max-width: 640sp"))
        bp.add_setter(self.nav, "collapsed", True)
        bp.add_setter(self.split, "collapsed", True)
        self.add_breakpoint(bp)

        self._actions()
        self.connect("close-request", self._on_close)
        self.connect("notify::is-active", lambda w, *a: w.is_active() and self.app.seen(self.buffer))
        self.set_buffer(None)

    # ------------------------------------------------------------ actions
    def _actions(self):
        def act(name, fn, accels=(), param=None):
            a = Gio.SimpleAction.new(name, param)
            a.connect("activate", fn)
            self.add_action(a)
            if accels:
                self.app.set_accels_for_action("win." + name, list(accels))
            return a

        act("toggle-view", lambda *a: self.toggle_view(), ["<Control>e"])
        act("toggle-members", lambda *a: self.members_btn.set_active(not self.members_btn.get_active()),
            ["<Control>p"])
        act("toggle-channels", lambda *a: self.channels_btn.set_active(not self.channels_btn.get_active()),
            ["F9"])
        act("mentions", lambda *a: self.mentions_btn.popup(), ["<Control><Shift>m"])
        act("zoom-in", lambda *a: self.zoom(1), ["<Control>plus", "<Control>equal", "<Control>KP_Add"])
        act("zoom-out", lambda *a: self.zoom(-1), ["<Control>minus", "<Control>KP_Subtract"])
        act("zoom-reset", lambda *a: self.zoom(0), ["<Control>0", "<Control>KP_0"])
        act("next-buffer", lambda *a: self.cycle(1), ["<Control>Page_Down", "<Alt>Down"])
        act("prev-buffer", lambda *a: self.cycle(-1), ["<Control>Page_Up", "<Alt>Up"])
        act("next-unread", lambda *a: self.next_unread(), ["<Alt>a", "<Control>j"])
        act("focus-entry", lambda *a: self.entry.grab_focus(), ["<Control>l"])
        def on_target(fn):   # the right-clicked buffer (asked once: asking clears it), else the current one
            return lambda *a: (lambda b: b and fn(b))(self._menu_target())
        act("close-buffer", on_target(self.app.close_buffer), ["<Control>w"])
        act("toggle-mute", on_target(lambda b: self.app.set_muted(b, not self.app.is_muted(b))))
        act("edit-topic", on_target(self.edit_topic))
        act("bans", on_target(self.show_bans))
        act("clear-buffer", on_target(self.app.clear_buffer))
        act("connect", on_target(lambda b: self.app.connect_network(b.network)))
        act("disconnect", on_target(lambda b: self.app.disconnect_network(b.network)))
        act("edit-network", on_target(lambda b: self.app.edit_network(b.network)))
        act("remove-network", on_target(lambda b: self.app.remove_network(b.network)))
        act("join", lambda *a: self.prompt_join())
        bg = Gio.SimpleAction.new_stateful("background", GLib.VariantType.new("s"), GLib.Variant("s", ""))
        bg.connect("activate", self._on_background)
        self.add_action(bg)
        self.bg_action = bg
        for i in range(1, 10):
            act(f"goto-{i}", lambda a, p, n=i: self.goto(n), [f"<Alt>{i}"])
        self.app.set_accels_for_action("app.preferences", ["<Control>comma"])
        self.app.set_accels_for_action("app.quit", ["<Control>q"])
        help_overlay = Gtk.Builder.new_from_string(translate_ui(SHORTCUTS_UI), -1).get_object("help_overlay")
        self.set_help_overlay(help_overlay)

    def _menu_target(self):
        b = self.menu_buffer or self.buffer
        self.menu_buffer = None
        return b

    def buffer_menu_model(self, b):
        m = Gio.Menu()
        zoom = Gio.MenuItem()
        zoom.set_attribute_value("custom", GLib.Variant("s", "zoom"))
        z = Gio.Menu()
        z.append_item(zoom)
        m.append_section(None, z)
        if b.kind != Buffer.SERVER:
            bgm = Gio.Menu()
            for name in self.app.library.backgrounds:
                bgm.append(name.capitalize(), f"win.background::{name}")
            sec = Gio.Menu()
            sec.append_submenu(_("Background"), bgm)
            if b.kind == Buffer.CHANNEL:
                sec.append(_("Change topic…"), "win.edit-topic")
                sec.append(_("Bans…"), "win.bans")
            sec.append(_("Unmute") if self.app.is_muted(b) else _("Mute"), "win.toggle-mute")
            sec.append(_("Clear"), "win.clear-buffer")
            sec.append(_("Leave and close") if b.kind == Buffer.CHANNEL else _("Close"), "win.close-buffer")
            m.append_section(None, sec)
        net = Gio.Menu()
        net.append(_("Join a channel…"), "win.join")
        if b.network.connected:
            net.append(_("Disconnect"), "win.disconnect")
        else:
            net.append(_("Connect"), "win.connect")
        net.append(_("Edit network…"), "win.edit-network")
        net.append(_("Remove network"), "win.remove-network")
        m.append_section(b.network.name, net)
        return m

    def _on_buf_menu(self, btn, *a):
        if btn.get_active() and self.buffer:
            self.menu_buffer = None
            self.bg_action.set_state(GLib.Variant("s", self.app.background_of(self.buffer)))
            pop = btn.get_popover()
            if isinstance(pop, Gtk.PopoverMenu):   # the same popover: a new one would not open
                pop.set_menu_model(self.buffer_menu_model(self.buffer))
            else:
                btn.set_menu_model(self.buffer_menu_model(self.buffer))
                pop = btn.get_popover()
            pop.add_child(self._zoom_row(), "zoom")

    def _on_background(self, action, param):
        b = self.menu_buffer or self.buffer
        self.menu_buffer = None
        if b:
            action.set_state(param)
            self.app.set_background(b, param.get_string())

    # ------------------------------------------------------------ sizes
    def _resizable(self, split, child, key, sign, lo, hi):
        """The sidebar of split, with a strip on its inner edge to drag its width (sign: +1 when
        the sidebar is on the left)."""
        w = self.app.settings.get(key)
        if w:
            split.set_min_sidebar_width(w)
            split.set_max_sidebar_width(w)
        handle = Gtk.Box(width_request=6, vexpand=True, cursor=Gdk.Cursor.new_from_name("col-resize"),
                         halign=Gtk.Align.END if sign > 0 else Gtk.Align.START,
                         tooltip_text=_("Drag to change the width"))
        drag = Gtk.GestureDrag()
        state = {}

        def where(x, y):   # the pointer in window coordinates: the handle moves while dragging
            ok, pt = handle.compute_point(self, Graphene.Point().init(x, y))
            return pt.x if ok else x

        def begin(g, x, y):
            state["x0"], state["w0"], state["start"] = where(x, y), child.get_width(), (x, y)

        def update(g, dx, dy):
            if "x0" not in state:
                return
            sx, sy = state["start"]
            x = where(sx + dx, sy + dy)
            top = max(lo, min(hi, int(self.get_width() * 0.45)))
            w = int(max(lo, min(top, state["w0"] + sign * (x - state["x0"]))))
            split.set_min_sidebar_width(w)
            split.set_max_sidebar_width(w)
            state["w"] = w

        def end(g, dx, dy):
            if "w" in state:
                self.app.settings.set(key, state["w"])
            state.clear()
        drag.connect("drag-begin", begin)
        drag.connect("drag-update", update)
        drag.connect("drag-end", end)
        handle.add_controller(drag)
        ov = Gtk.Overlay(child=child)
        ov.add_overlay(handle)
        return ov

    def _zoom_view(self):
        p = self.pages.get(id(self.buffer)) if self.buffer else None
        return "comic" if p and p.comic and p.get_visible_child_name() == "comic" else "text"

    def zoom(self, step):
        """Bigger (1), smaller (-1) or back to normal (0): the letters of the text view, or the
        number of comic panels side by side."""
        s = self.app.settings
        if self._zoom_view() == "comic":
            n = int(s.get("comic_panels_per_row") or 2)
            n = 2 if step == 0 else max(1, min(6, n - step))
            s.set("comic_panels_per_row", n)
        else:
            fd = Pango.FontDescription.from_string(s.get("text_font") or "Monospace 11")
            size = fd.get_size() / Pango.SCALE if fd.get_size() else TEXT_SIZE
            size = TEXT_SIZE if step == 0 else max(6, min(32, round(size) + step))
            fd.set_size(int(size * Pango.SCALE))
            s.set("text_font", fd.to_string())
        self.app.restyle()
        if getattr(self, "_zoom_label", None) is not None:
            self._zoom_label.set_label(self._zoom_text())

    def _zoom_text(self):
        s = self.app.settings
        if self._zoom_view() == "comic":
            n = int(s.get("comic_panels_per_row") or 2)
            return _("{n} per row").format(n=n)
        fd = Pango.FontDescription.from_string(s.get("text_font") or "Monospace 11")
        size = fd.get_size() / Pango.SCALE if fd.get_size() else TEXT_SIZE
        return f"{round(size / TEXT_SIZE * 100)}%"

    def _zoom_row(self):
        box = Gtk.Box(spacing=6, halign=Gtk.Align.CENTER, margin_start=6, margin_end=6)
        out = Gtk.Button(icon_name="zoom-out-symbolic", action_name="win.zoom-out", tooltip_text=_("Smaller (Ctrl+−)"))
        inn = Gtk.Button(icon_name="zoom-in-symbolic", action_name="win.zoom-in", tooltip_text=_("Bigger (Ctrl++)"))
        self._zoom_label = Gtk.Button(label=self._zoom_text(), action_name="win.zoom-reset",
                                      tooltip_text=_("Normal size (Ctrl+0)"), width_request=96)
        for b in (out, self._zoom_label, inn):
            b.add_css_class("flat")
        out.add_css_class("circular")
        inn.add_css_class("circular")
        box.append(out)
        box.append(self._zoom_label)
        box.append(inn)
        return box

    # ------------------------------------------------------------ buffers
    def page_for(self, b):
        p = self.pages.get(id(b))
        if p is None:
            p = BufferPage(self.app, b)
            self.pages[id(b)] = p
            self.stack.add_child(p)
        return p

    # ------------------------------------------------------------ sending files
    def toast(self, text, timeout=4):
        t = Adw.Toast(title=GLib.markup_escape_text(text), timeout=timeout)
        self.toasts.add_toast(t)
        return t

    def choose_files(self):
        if self.buffer is None:
            return
        d = Gtk.FileDialog(title=_("Send a file"))

        def picked(dlg, res):
            try:
                files = dlg.open_multiple_finish(res)
            except GLib.Error:
                return
            self.send_files([files.get_item(i) for i in range(files.get_n_items())])
        d.open_multiple(self, None, picked)

    def send_files(self, files):
        """Read each file and offer to upload it, one after the other."""
        if self.buffer is None or not files:
            return
        f, rest = files[0], files[1:]
        info = None
        try:
            info = f.query_info("standard::size,standard::content-type,standard::display-name",
                                Gio.FileQueryInfoFlags.NONE, None)
        except GLib.Error as e:
            self.toast(_("Cannot read {name}: {e}").format(name=f.get_basename(), e=e.message))
        if info is not None and info.get_size() > MAX_UPLOAD:
            self.toast(_("{name} is too large to send (more than {mb} MB)").format(
                name=info.get_display_name(), mb=MAX_UPLOAD // 1048576))
            info = None
        if info is None:
            self.send_files(rest)
            return

        def loaded(file, res):
            try:
                ok, data, _etag = file.load_contents_finish(res)
            except GLib.Error as e:
                self.toast(_("Cannot read {name}: {e}").format(name=file.get_basename(), e=e.message))
                self.send_files(rest)
                return
            ctype = Gio.content_type_get_mime_type(info.get_content_type()) or "application/octet-stream"
            self.offer_upload(info.get_display_name(), ctype, bytes(data), then=lambda: self.send_files(rest))
        f.load_contents_async(None, loaded)

    def send_picture(self, texture):
        """A pasted picture: as a PNG named after the moment."""
        import time
        data = texture.save_to_png_bytes().get_data()
        self.offer_upload(time.strftime("picture-%Y%m%d-%H%M%S.png"), "image/png", bytes(data))

    def offer_upload(self, name, ctype, data, then=None):
        """Ask first: the file goes to a server, and anyone with the link can open it."""
        from .. import upload
        b = self.buffer
        if b is None:
            return
        size = GLib.format_size(len(data))
        d = Adw.AlertDialog(heading=_("Send {name}?").format(name=name),
                            body=_("{size}. It is uploaded to {dest}; anyone with the link can open it. "
                                   "The link is put in your message line, so you can add text before you "
                                   "send it.").format(size=size, dest=upload.destination_label(self.app, b)))
        if ctype.startswith("image/"):
            try:
                tex = Gdk.Texture.new_from_bytes(GLib.Bytes.new(data))
                pic = Gtk.Picture.new_for_paintable(tex)
                pic.set_can_shrink(True)
                pic.set_size_request(-1, 180)
                d.set_extra_child(pic)
            except GLib.Error:
                pass
        d.add_response("cancel", _("Cancel"))
        d.add_response("send", _("Upload"))
        d.set_response_appearance("send", Adw.ResponseAppearance.SUGGESTED)
        d.set_default_response("send")
        d.set_close_response("cancel")

        def answered(dlg, res):
            if dlg.choose_finish(res) == "send":
                busy = self.toast(_("Uploading {name}…").format(name=name), timeout=0)

                def done(url, err):
                    busy.dismiss()
                    if url:
                        self.put_link(b, url)
                    else:
                        self.toast(_("Uploading {name} failed: {e}").format(name=name, e=err), timeout=8)
                upload.upload(self.app, b, name, ctype, data, done)
            if then:
                then()
        d.choose(self, None, answered)

    def put_link(self, b, url):
        """Put an uploaded file's link in the message line of the buffer it was meant for."""
        if self.buffer is b:
            e = self.entry
            text = e.get_text()
            pos = e.get_position()
            ins = ("" if pos == 0 or text[pos - 1:pos] == " " else " ") + url + " "
            e.set_text(text[:pos] + ins + text[pos:])
            e.set_position(pos + len(ins))
            e.grab_focus()
        else:
            d = self.entry.drafts.get(id(b), "")
            self.entry.drafts[id(b)] = (d + " " if d and not d.endswith(" ") else d) + url + " "
            self.toast(_("The link is in the message line of {name}").format(name=b.label))

    # ------------------------------------------------------------ mentions
    def _mentions_button(self):
        icon = Gtk.Image(icon_name="balloon-mention-symbolic")
        self.mentions_badge = Gtk.Label(halign=Gtk.Align.END, valign=Gtk.Align.START, visible=False,
                                        can_target=False)
        self.mentions_badge.add_css_class("balloon-badge")
        self.mentions_badge.add_css_class("highlight")
        self.mentions_badge.add_css_class("balloon-corner")
        ov = Gtk.Overlay(child=icon)
        ov.add_overlay(self.mentions_badge)
        self.mentions_list = Gtk.ListBox(selection_mode=Gtk.SelectionMode.NONE)
        self.mentions_list.add_css_class("navigation-sidebar")
        self.mentions_list.set_placeholder(Gtk.Label(label=_("Nobody has mentioned you yet"), margin_top=24,
                                                     margin_bottom=24, margin_start=12, margin_end=12,
                                                     css_classes=["dim-label"]))
        self.mentions_list.connect("row-activated", self._on_mention)
        sc = Gtk.ScrolledWindow(hscrollbar_policy=Gtk.PolicyType.NEVER, propagate_natural_height=True,
                                max_content_height=460, min_content_width=360, child=self.mentions_list)
        head = Gtk.Box(spacing=6, margin_start=8, margin_end=4, margin_bottom=4)
        title = Gtk.Label(label=_("Mentions"), xalign=0, hexpand=True)
        title.add_css_class("heading")
        clear = Gtk.Button(label=_("Clear"), tooltip_text=_("Empty this list"))
        clear.add_css_class("flat")
        clear.connect("clicked", lambda b: self.app.clear_mentions())
        self.mentions_clear = clear
        head.append(title)
        head.append(clear)
        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, margin_top=4, width_request=380)
        box.append(head)
        box.append(sc)
        pop = Gtk.Popover(child=box)
        pop.connect("show", lambda p: self._fill_mentions())
        self.mentions_btn = Gtk.MenuButton(child=ov, popover=pop, tooltip_text=_("Mentions (Ctrl+Shift+M)"))
        self.mentions_changed()
        return self.mentions_btn

    def mentions_changed(self):
        n = self.app.mentions_unseen
        self.mentions_badge.set_label(str(n) if n < 100 else "99+")
        self.mentions_badge.set_visible(n > 0)
        if self.mentions_btn.get_popover().get_visible():
            self._fill_mentions()

    def _fill_mentions(self):
        self.app.mentions_unseen = 0
        self.mentions_badge.set_visible(False)
        self.mentions_list.remove_all()
        s = self.app.settings
        th = TEXT_THEMES.get(s.get("text_theme"), TEXT_THEMES["adwaita"])
        dark = Adw.StyleManager.get_default().get_dark()
        found = self.app.live_mentions()
        self.mentions_clear.set_sensitive(bool(found))
        for b, line in found[:100]:
            row = Gtk.ListBoxRow()
            row.mention = (b, line)
            box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2, margin_top=4, margin_bottom=4)
            where = Gtk.Box(spacing=6)
            place = Gtk.Label(label=f"{b.label} · {b.network.name}", xalign=0, hexpand=True,
                              ellipsize=3)
            place.add_css_class("caption-heading")
            when = Gtk.Label(label=_mention_time(line.time), xalign=1)
            when.add_css_class("caption")
            when.add_css_class("dim-label")
            where.append(place)
            where.append(when)
            nick = GLib.markup_escape_text(line.nick or "")
            if s.get("nick_colors") and line.nick:
                nick = f'<span foreground="{nick_color(line.nick, th, dark)}">{nick}</span>'
            text = GLib.markup_escape_text(protocol.strip(line.text))
            msg = Gtk.Label(use_markup=True, xalign=0, wrap=True, wrap_mode=2, lines=3, ellipsize=3,
                            max_width_chars=48, label=f"<b>{nick}</b>  {text}")
            box.append(where)
            box.append(msg)
            row.set_child(box)
            self.mentions_list.append(row)

    def _on_mention(self, lb, row):
        b, line = row.mention
        self.mentions_btn.popdown()
        self.show_buffer(b)
        GLib.timeout_add(150, lambda: (self.page_for(b).go_to(line), False)[1])

    def drop_page(self, b):
        if b is self.buffer:   # closed while shown (The Lounge closes it later): go to its network
            net = b.network
            nxt = net.server if net in self.app.session.networks and net.server is not b else None
            if nxt is None:
                nxt = next((x for x in self.ordered_buffers() if x is not b), None)
            self.set_buffer(nxt)
        p = self.pages.pop(id(b), None)
        if p:
            p.text.destroy_view()
            if p.comic:
                p.comic.destroy_view()
            self.stack.remove(p)

    def show_buffer(self, b):
        self.set_buffer(b)
        if self.nav.get_collapsed():  # narrow: the list lies over the chat
            self.nav.set_show_sidebar(False)

    def set_buffer(self, b):
        old = self.buffer
        if old is not None and getattr(self, "_buf_hids", None):
            for h in self._buf_hids:
                old.disconnect(h)
            for h in self._net_hids:
                old.network.disconnect(h)
        self._buf_hids, self._net_hids = [], []
        self.buffer = b
        if self.is_active():
            self.app.seen(b)
        self.entry.switch(old, b)
        if b is None:
            self.stack.set_visible_child_name("empty")
            self.title.set_title("Sloppy Balloon")
            self.title.set_subtitle("")
            self.input_box.set_sensitive(False)
            self.view_box.set_sensitive(False)
            self.members_btn.set_sensitive(False)
            self.buf_menu.set_sensitive(False)
            self.banner.set_revealed(False)
            self.topic_stack.set_visible_child_name("show")
            self.topic_rev.set_reveal_child(False)
            self.members.set_buffer(None)
            return
        self.input_box.set_sensitive(True)
        self.buf_menu.set_sensitive(True)
        page = self.page_for(b)
        view = self.app.view_of(b)
        page.show(view)
        self.view_box.set_sensitive(b.kind != Buffer.SERVER)
        self._syncing = True
        (self.view_comic if view == "comic" and b.kind != Buffer.SERVER else self.view_text).set_active(True)
        self._syncing = False
        self.stack.set_visible_child(page)
        self.members_btn.set_sensitive(b.kind == Buffer.CHANNEL)
        self.split.set_show_sidebar(b.kind == Buffer.CHANNEL and self.app.settings.get("show_members"))
        self.members.set_buffer(b if b.kind == Buffer.CHANNEL else None)
        self._buf_hids = [b.connect("topic", lambda bb: self._update_title()),
                          b.connect("state", lambda bb: self._update_title()),
                          b.connect("members", lambda bb: self._update_title())]
        self._net_hids = [b.network.connect("state", lambda n: self._update_title()),
                          b.network.connect("nick", lambda n: self._update_title())]
        self._update_title()
        self.sidebar.select(b)
        b.mark_read()
        self.app.on_buffer_shown(b)
        GLib.idle_add(lambda: (self.entry.grab_focus_without_selecting(), False)[1])

    def show_bans(self, b):
        if b.kind == Buffer.CHANNEL:
            from .bans import BanList
            BanList(self.app, b).present(self)

    # ------------------------------------------------------------ topic
    def _topic_area(self):
        """The topic above the conversation: wrapped over as many lines as it needs;
        double-click it to change it in place (Enter saves, Escape cancels)."""
        self.topic_buffer = None
        self.topic_bar = Gtk.Label(xalign=0, wrap=True, wrap_mode=Pango.WrapMode.WORD_CHAR,
                                   margin_start=12, margin_end=12, margin_top=4, margin_bottom=4,
                                   tooltip_text=_("Double-click to change the topic"))
        self.topic_bar.add_css_class("balloon-topic")
        click = Gtk.GestureClick()
        click.connect("pressed", lambda g, n, x, y: n == 2 and self.buffer and self.edit_topic(self.buffer))
        self.topic_bar.add_controller(click)

        self.topic_text = Gtk.TextView(wrap_mode=Gtk.WrapMode.WORD_CHAR, hexpand=True, accepts_tab=False,
                                       top_margin=4, bottom_margin=4, left_margin=6, right_margin=6)
        self.topic_text.add_css_class("balloon-topic-edit")
        key = Gtk.EventControllerKey()
        key.connect("key-pressed", self._on_topic_key)
        self.topic_text.add_controller(key)
        save = Gtk.Button(label=_("Save"), valign=Gtk.Align.START)
        save.add_css_class("suggested-action")
        save.connect("clicked", lambda b: self._save_topic())
        cancel = Gtk.Button(icon_name="window-close-symbolic", tooltip_text=_("Cancel (Escape)"),
                            valign=Gtk.Align.START)
        cancel.add_css_class("flat")
        cancel.connect("clicked", lambda b: self._end_topic())
        edit = Gtk.Box(spacing=6, margin_start=8, margin_end=8, margin_top=4, margin_bottom=4)
        edit.append(self.topic_text)
        edit.append(save)
        edit.append(cancel)

        self.topic_stack = Gtk.Stack(transition_type=Gtk.StackTransitionType.CROSSFADE, vhomogeneous=False,
                                     interpolate_size=True)
        self.topic_stack.add_named(self.topic_bar, "show")
        self.topic_stack.add_named(edit, "edit")
        return self.topic_stack

    def edit_topic(self, b):
        if b.kind != Buffer.CHANNEL:
            return
        if b is not self.buffer:
            self.app.show_buffer(b)
        self.topic_buffer = b
        tb = self.topic_text.get_buffer()
        tb.set_text(b.topic or "")
        tb.select_range(tb.get_end_iter(), tb.get_end_iter())
        self.topic_stack.set_visible_child_name("edit")
        self.topic_rev.set_reveal_child(True)
        self.topic_text.grab_focus()

    def _on_topic_key(self, ctrl, keyval, keycode, state):
        if keyval in (Gdk.KEY_Return, Gdk.KEY_KP_Enter):
            self._save_topic()
            return True
        if keyval == Gdk.KEY_Escape:
            self._end_topic()
            return True
        return False

    def _save_topic(self):
        b = self.topic_buffer
        tb = self.topic_text.get_buffer()
        text = " ".join(tb.get_text(tb.get_start_iter(), tb.get_end_iter(), False).split("\n")).strip()
        if b is not None and text != (b.topic or "").strip():
            b.network.backend.set_topic(b, text)
        self._end_topic()

    def _end_topic(self):
        self.topic_buffer = None
        self.topic_stack.set_visible_child_name("show")
        self._update_title()
        self.entry.grab_focus_without_selecting()

    def _update_title(self):
        b = self.buffer
        if not b:
            return
        net = b.network
        self.title.set_title(b.label)
        if b.kind == Buffer.CHANNEL:
            n = len(b.members)
            sub = (_("1 person") if n == 1 else _("{n} people").format(n=n)) if b.joined else \
                _("not in the channel")
        elif b.kind == Buffer.QUERY:
            sub = _("private conversation")
        else:
            sub = net.status
        self.title.set_subtitle(f"{net.name} · {sub}" if b.kind != Buffer.SERVER else sub)
        topic = protocol.strip(b.topic or "")
        self.topic_bar.set_text(topic)
        if self.topic_stack.get_visible_child_name() == "edit" and self.topic_buffer is not b:
            self.topic_stack.set_visible_child_name("show")
        self.topic_rev.set_reveal_child(bool(topic) or self.topic_stack.get_visible_child_name() == "edit")
        self.nick_btn.set_label(net.nick or "?")
        self.banner.set_title(_("{net}: {status}").format(net=net.name, status=net.status or _("Disconnected")))
        self.banner.set_revealed(not net.connected)
        self.me_portrait.set_look(self.app.cast.self_look)

    def _on_channels_shown(self, *a):
        if not self.nav.get_collapsed():
            self.app.settings.set("show_channels", self.nav.get_show_sidebar())

    def _on_members_shown(self, *a):
        if self.buffer is not None and self.buffer.kind == Buffer.CHANNEL and not self.split.get_collapsed():
            self.app.settings.set("show_members", self.split.get_show_sidebar())

    def _on_view_toggled(self, btn):
        if getattr(self, "_syncing", False) or not self.buffer:
            return
        view = "comic" if self.view_comic.get_active() else "text"
        self.app.set_view(self.buffer, view)
        self.page_for(self.buffer).show(view)

    def toggle_view(self):
        if self.buffer and self.buffer.kind != Buffer.SERVER:
            (self.view_text if self.view_comic.get_active() else self.view_comic).set_active(True)

    def page(self, direction):
        if self.buffer:
            self.page_for(self.buffer).current().page(direction)

    def ordered_buffers(self):
        return [b for n in self.app.session.networks for b in n.ordered()]

    def cycle(self, d):
        bs = self.ordered_buffers()
        if not bs:
            return
        i = bs.index(self.buffer) if self.buffer in bs else -1
        self.show_buffer(bs[(i + d) % len(bs)])

    def goto(self, n):
        bs = self.ordered_buffers()
        if n - 1 < len(bs):
            self.show_buffer(bs[n - 1])

    def next_unread(self):
        bs = self.ordered_buffers()
        if not bs:
            return
        i = bs.index(self.buffer) if self.buffer in bs else -1
        order = bs[i + 1:] + bs[:i + 1]
        for b in order:
            if b.highlights:
                return self.show_buffer(b)
        for b in order:
            if b.unread:
                return self.show_buffer(b)

    def restyle(self):
        for p in self.pages.values():
            p.text.restyle()
            if p.comic:
                p.comic.restyle()
        self.members.refresh()
        self.me_portrait.set_look(self.app.cast.self_look)

    def _on_nick_clicked(self, btn):
        if not self.buffer:
            return
        net = self.buffer.network
        d = Adw.AlertDialog(heading=_("Change nickname"), body=_("Your new nickname on {net}").format(net=net.name))
        e = Gtk.Entry(text=net.nick, activates_default=True)
        d.set_extra_child(e)
        d.add_response("cancel", _("Cancel"))
        d.add_response("ok", _("Change"))
        d.set_response_appearance("ok", Adw.ResponseAppearance.SUGGESTED)
        d.set_default_response("ok")

        def done(dlg, resp):
            if resp == "ok" and e.get_text().strip():
                self.app.send_input(self.buffer.network.server, "/nick " + e.get_text().strip().split()[0])
        d.connect("response", done)
        d.present(self)

    def prompt_join(self):
        b = self._menu_target()
        if not b:
            return
        d = Adw.AlertDialog(heading=_("Join a channel"), body=_("Channel on {net}").format(net=b.network.name))
        e = Gtk.Entry(text="#", activates_default=True)
        d.set_extra_child(e)
        d.add_response("cancel", _("Cancel"))
        d.add_response("ok", _("Join"))
        d.set_response_appearance("ok", Adw.ResponseAppearance.SUGGESTED)
        d.set_default_response("ok")

        def done(dlg, resp):
            t = e.get_text().strip()
            if resp == "ok" and t and t != "#":
                self.app.send_input(b.network.server, "/join " + t)
        d.connect("response", done)
        d.present(self)

    def _on_close(self, *a):
        w = self.app.settings.get("window") or {}
        if not self.is_maximized():
            w["width"], w["height"] = self.get_default_size()
        w["maximized"] = self.is_maximized()
        self.app.settings.set("window", w)
        if self.buffer:
            self.app.settings.set("last_buffer", [self.buffer.network.name, self.buffer.name])
        return False


def translate_ui(xml):
    import re
    from xml.sax.saxutils import escape
    return re.sub(r'(<property name="title"[^>]*>)([^<]+)(</property>)',
                  lambda m: m.group(1) + escape(_(m.group(2))) + m.group(3), xml)


SHORTCUTS_UI = """<?xml version="1.0" encoding="UTF-8"?>
<interface>
  <object class="GtkShortcutsWindow" id="help_overlay">
    <property name="modal">True</property>
    <child>
      <object class="GtkShortcutsSection">
        <property name="section-name">shortcuts</property>
        <child>
          <object class="GtkShortcutsGroup">
            <property name="title" translatable="yes">General</property>
            <child><object class="GtkShortcutsShortcut"><property name="accelerator">&lt;Control&gt;e</property><property name="title">Comic / text view</property></object></child>
            <child><object class="GtkShortcutsShortcut"><property name="accelerator">&lt;Control&gt;p</property><property name="title">Show or hide people</property></object></child>
            <child><object class="GtkShortcutsShortcut"><property name="accelerator">F9</property><property name="title">Show or hide networks and channels</property></object></child>
            <child><object class="GtkShortcutsShortcut"><property name="accelerator">&lt;Control&gt;&lt;Shift&gt;m</property><property name="title">Mentions</property></object></child>
            <child><object class="GtkShortcutsShortcut"><property name="accelerator">&lt;Control&gt;plus &lt;Control&gt;minus</property><property name="title">Bigger / smaller (letters or comic panels)</property></object></child>
            <child><object class="GtkShortcutsShortcut"><property name="accelerator">&lt;Control&gt;0</property><property name="title">Normal size</property></object></child>
            <child><object class="GtkShortcutsShortcut"><property name="accelerator">&lt;Control&gt;comma</property><property name="title">Preferences</property></object></child>
            <child><object class="GtkShortcutsShortcut"><property name="accelerator">&lt;Control&gt;q</property><property name="title">Quit</property></object></child>
          </object>
        </child>
        <child>
          <object class="GtkShortcutsGroup">
            <property name="title" translatable="yes">Channels</property>
            <child><object class="GtkShortcutsShortcut"><property name="accelerator">&lt;Control&gt;Page_Down &lt;Alt&gt;Down</property><property name="title">Next channel</property></object></child>
            <child><object class="GtkShortcutsShortcut"><property name="accelerator">&lt;Control&gt;Page_Up &lt;Alt&gt;Up</property><property name="title">Previous channel</property></object></child>
            <child><object class="GtkShortcutsShortcut"><property name="accelerator">&lt;Alt&gt;1...9</property><property name="title">Go to channel 1 to 9</property></object></child>
            <child><object class="GtkShortcutsShortcut"><property name="accelerator">&lt;Control&gt;j &lt;Alt&gt;a</property><property name="title">Next unread channel</property></object></child>
            <child><object class="GtkShortcutsShortcut"><property name="accelerator">&lt;Control&gt;w</property><property name="title">Leave / close channel</property></object></child>
          </object>
        </child>
        <child>
          <object class="GtkShortcutsGroup">
            <property name="title" translatable="yes">Typing</property>
            <child><object class="GtkShortcutsShortcut"><property name="accelerator">Tab</property><property name="title">Complete nickname, channel or command</property></object></child>
            <child><object class="GtkShortcutsShortcut"><property name="accelerator">Up Down</property><property name="title">Earlier lines</property></object></child>
            <child><object class="GtkShortcutsShortcut"><property name="accelerator">Page_Up Page_Down</property><property name="title">Scroll</property></object></child>
            <child><object class="GtkShortcutsShortcut"><property name="accelerator">&lt;Control&gt;l</property><property name="title">Go to the input line</property></object></child>
          </object>
        </child>
      </object>
    </child>
  </object>
</interface>
"""
