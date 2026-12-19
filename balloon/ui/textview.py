"""The classic IRC view of a buffer: a read-only text view with timestamps,
coloured nicks, mIRC formatting and clickable links."""
import re
import time

from gi.repository import Adw, Gdk, GLib, Gtk, Pango

from ..comic.engine import find_urls, is_image_url

from .. import model
from ..i18n import _, day_label
from ..irc import protocol
from .themes import TEXT_THEMES, nick_color

URL = re.compile(r"(?i)\b((?:https?|ftp|ircs?|gemini)://[^\s<>\"'\x00-\x1f]+|www\.[^\s<>\"'\x00-\x1f]+)")
EVENT_SYMBOL = {model.JOIN: "→", model.PART: "←", model.QUIT: "⇠", model.KICK: "✖", model.NICK: "↻",
                model.TOPIC: "✎", model.MODE: "⚙", model.INVITE: "✉", model.AWAY: "☾"}
FOLDED = (model.JOIN, model.PART, model.QUIT, model.NICK)
MARGIN = 12


class Fold:
    """A run of joins, parts and nick changes shown as one line that opens with a click."""

    def __init__(self, tb):
        end = tb.get_end_iter()
        self.start = tb.create_mark(None, end, True)
        self.end = tb.create_mark(None, end, True)
        self.lines, self.open = [], False
        self.tag = tb.create_tag(None)
        self.tag.fold = self


def _names(nicks):
    seen = list(dict.fromkeys(nicks))
    if len(seen) <= 4:
        return ", ".join(seen)
    return _("{names} and {n} more").format(names=", ".join(seen[:3]), n=len(seen) - 3)


def fold_summary(lines):
    joined = [l.nick for l in lines if l.kind == model.JOIN]
    left = [l.nick for l in lines if l.kind == model.PART]
    quit_ = [l.nick for l in lines if l.kind == model.QUIT]
    parts = []
    for who, one, many in ((joined, "{n} joined", "{names} joined"), (left, "{n} left", "{names} left"),
                           (quit_, "{n} quit", "{names} quit")):
        if len(set(who)) == 1:
            parts.append(_(one).format(n=who[0]))
        elif who:
            parts.append(_(many).format(names=_names(who)))
    for l in [l for l in lines if l.kind == model.NICK][:3]:
        new = (l.extra or {}).get("new")
        parts.append(_("{o} is now known as {n}").format(o=l.nick, n=new) if new else protocol.strip(l.text))
    nicks = len([l for l in lines if l.kind == model.NICK])
    if nicks > 3:
        parts.append(_("{n} more nick changes").format(n=nicks - 3))
    return " · ".join(parts)


class ChatText(Gtk.ScrolledWindow):
    def __init__(self, app, buf):
        super().__init__(hscrollbar_policy=Gtk.PolicyType.NEVER, vexpand=True, hexpand=True)
        self.app, self.buf = app, buf
        self.view = Gtk.TextView(editable=False, cursor_visible=False, wrap_mode=Gtk.WrapMode.WORD_CHAR,
                                 left_margin=MARGIN, right_margin=MARGIN, top_margin=8, bottom_margin=8,
                                 pixels_below_lines=2)
        self.view.add_css_class("balloon-chat")
        self.set_child(self.view)
        self.tb = self.view.get_buffer()
        self.end_mark = self.tb.create_mark("end", self.tb.get_end_iter(), False)
        self.nick_tags = {}
        self.fmt_tags = {}
        self.indent_tags = {}
        self.hl_marks = {}
        self.fold = None
        self._ins = None
        self.last_day = None
        self.stick = True
        self._make_tags()
        click = Gtk.GestureClick()
        click.connect("released", self._on_click)
        self.view.add_controller(click)
        motion = Gtk.EventControllerMotion()
        motion.connect("motion", self._on_motion)
        self.view.add_controller(motion)
        # scrolling up lets go of the end at once (wheel, touchpad), however little
        wheel = Gtk.EventControllerScroll(flags=Gtk.EventControllerScrollFlags.VERTICAL)
        wheel.set_propagation_phase(Gtk.PropagationPhase.CAPTURE)
        wheel.connect("scroll", self._on_wheel)
        self.add_controller(wheel)
        self._last = (0.0, 0.0)          # the adjustment's value and upper, last seen
        self.get_vadjustment().connect("value-changed", self._on_scroll)
        self.get_vadjustment().connect("changed", self._on_adj_changed)
        self.hids = [buf.connect("line", lambda b, line: self.add_line(line)),
                     buf.connect("cleared", lambda b: self.reload())]
        self.reload()

    def destroy_view(self):
        for h in self.hids:
            self.buf.disconnect(h)

    # ------------------------------------------------------------ tags
    def _make_tags(self):
        t = self.tb.get_tag_table()
        for tag in list(self.nick_tags.values()) + list(self.fmt_tags.values()) + list(self.indent_tags.values()):
            t.remove(tag)
        self.indent_tags = {}
        for name in ("time", "event", "self", "hl", "link", "notice", "error", "day", "action", "motd", "nick-self"):
            old = t.lookup(name)
            if old:
                t.remove(old)
        self.nick_tags, self.fmt_tags = {}, {}
        th = self.theme()
        dark = self.dark()
        dim = th["dim"] or ("#9a9996" if dark else "#77767b")
        accent = th["accent"] or ("#78aeed" if dark else "#1c71d8")
        hl = th["hl"] or ("#4a3c10" if dark else "#fcf3c8")
        self.tb.create_tag("time", foreground=dim, scale=0.9, font_features="tnum")
        self.tb.create_tag("event", foreground=dim, scale=0.95)
        self.tb.create_tag("motd", family="Monospace", scale=0.95)
        self.tb.create_tag("self", weight=Pango.Weight.BOLD)
        self.tb.create_tag("hl", paragraph_background=hl)
        self.tb.create_tag("link", foreground=accent, underline=Pango.Underline.SINGLE)
        self.tb.create_tag("notice", style=Pango.Style.ITALIC)
        self.tb.create_tag("action", style=Pango.Style.ITALIC)
        self.tb.create_tag("error", foreground="#e01b24" if not dark else "#ff7b63", weight=Pango.Weight.BOLD)
        self.tb.create_tag("day", foreground=dim, justification=Gtk.Justification.CENTER, scale=0.85,
                           pixels_above_lines=6, pixels_below_lines=6, weight=Pango.Weight.BOLD)

    def theme(self):
        return TEXT_THEMES.get(self.app.settings.get("text_theme"), TEXT_THEMES["adwaita"])

    def dark(self):
        th = self.theme()
        if th["bg"]:
            r, g, b = (int(th["bg"][i:i + 2], 16) for i in (1, 3, 5))
            return (r * 0.3 + g * 0.59 + b * 0.11) < 128
        return Adw.StyleManager.get_default().get_dark()

    def nick_tag(self, nick, me=False):
        if me:
            key = "\x00self"
        else:
            key = nick.lower()
        tag = self.nick_tags.get(key)
        if tag is None:
            th = self.theme()
            if me:
                color = th["accent"] or ("#78aeed" if self.dark() else "#1c71d8")
            elif self.app.settings.get("nick_colors"):
                color = nick_color(nick, th, self.dark())
            else:
                color = None
            tag = self.tb.create_tag(None, weight=Pango.Weight.BOLD)
            if color:
                tag.set_property("foreground", color)
            self.nick_tags[key] = tag
        return tag

    def fmt_tag(self, st):
        key = tuple(sorted((k, v) for k, v in st.items() if v))
        if not key:
            return None
        tag = self.fmt_tags.get(key)
        if tag is None:
            tag = self.tb.create_tag(None)
            fg, bg = st.get("fg"), st.get("bg")
            if st.get("reverse"):
                fg, bg = bg or "#ffffff", fg or "#000000"
            if st.get("bold"):
                tag.set_property("weight", Pango.Weight.BOLD)
            if st.get("italic"):
                tag.set_property("style", Pango.Style.ITALIC)
            if st.get("underline"):
                tag.set_property("underline", Pango.Underline.SINGLE)
            if st.get("strike"):
                tag.set_property("strikethrough", True)
            if st.get("mono"):
                tag.set_property("family", "Monospace")
            if self.app.settings.get("mirc_colors"):
                if fg:
                    tag.set_property("foreground", fg)
                if bg:
                    tag.set_property("background", bg)
            self.fmt_tags[key] = tag
        return tag

    # ------------------------------------------------------------ content
    def reload(self):
        self.tb.set_text("")
        self._make_tags()
        self.last_day = None
        self.fold = None
        self.hl_marks = {}
        lines = self.buf.lines[-5000:]
        for i, line in enumerate(lines):
            # previews only for the last few lines: not a request for every link in the backlog
            self.add_line(line, scroll=False, preview=i >= len(lines) - PREVIEW_BACKLOG)
        GLib.idle_add(self.scroll_to_end)

    def restyle(self):
        self.reload()

    def _here(self):
        return self.tb.get_iter_at_mark(self._ins) if self._ins else self.tb.get_end_iter()

    def _insert(self, text, *tags):
        it = self._here()
        tags = [t for t in tags if t is not None]
        if tags:
            self.tb.insert_with_tags(it, text, *tags)
        else:
            self.tb.insert(it, text)

    def _insert_text(self, text, base_tags=()):
        for chunk, st in protocol.format_spans(text):
            ft = self.fmt_tag(st)
            pos = 0
            for m in URL.finditer(chunk):
                if m.start() > pos:
                    self._insert(chunk[pos:m.start()], ft, *base_tags)
                url = m.group(1).rstrip(".,;:!?)]}'\"")
                if "(" in url and m.group(1).endswith(")"):
                    url += ")"
                tag = self.tb.create_tag(None)
                tag.url = url if "://" in url else "https://" + url
                self._insert(url, self.tb.get_tag_table().lookup("link"), tag, ft, *base_tags)
                pos = m.start() + len(url)
            if pos < len(chunk):
                self._insert(chunk[pos:], ft, *base_tags)

    # ------------------------------------------------------------ hanging indent
    def _width(self, parts):
        """Pixel width of the text before a message: [(text, scale, bold, italic)]."""
        lay = self.view.create_pango_layout("")
        attrs, text = Pango.AttrList(), b""
        for t, scale, bold, italic in parts:
            a0 = len(text)
            text += t.encode()
            got = [Pango.attr_font_features_new("tnum")]
            if scale != 1:
                got.append(Pango.attr_scale_new(scale))
            if bold:
                got.append(Pango.attr_weight_new(Pango.Weight.BOLD))
            if italic:
                got.append(Pango.attr_style_new(Pango.Style.ITALIC))
            for a in got:
                a.start_index, a.end_index = a0, len(text)
                attrs.insert(a)
        lay.set_text(text.decode(), -1)
        lay.set_attributes(attrs)
        return lay.get_pixel_size()[0]

    def indent_tag(self, w, first=True):
        """Wrapped lines (and previews: first=False) start where the message text starts."""
        key = (w, first)
        tag = self.indent_tags.get(key)
        if tag is None:
            # GTK 4: a negative indent moves the wrapped lines, not the first one
            if first:
                tag = self.tb.create_tag(None, left_margin=MARGIN, indent=-w)
            else:
                tag = self.tb.create_tag(None, left_margin=MARGIN + w)
            self.indent_tags[key] = tag
        return tag

    # ------------------------------------------------------------ lines
    def add_line(self, line, scroll=True, preview=True):
        mode = self.app.settings.get("joins")
        folds = line.kind in FOLDED and not line.self
        if folds and mode == "hide":
            return
        at_end = self.stick
        day = day_label(line.time)
        if day != self.last_day:
            self.fold = None
            if self.last_day is not None or self.tb.get_char_count() == 0:
                if self.tb.get_char_count():
                    self._insert("\n")
                self._insert(f"— {day} —", self.tb.get_tag_table().lookup("day"))
            self.last_day = day
        if folds and mode == "compact" and self.fold is not None:
            self.fold.lines.append(line)
            self._draw_fold(self.fold)
        else:
            if self.tb.get_char_count():
                self._insert("\n")
            if folds and mode == "compact":
                self.fold = Fold(self.tb)
                self.fold.lines.append(line)
                self._draw_fold(self.fold)
            else:
                self.fold = None
                w = self._write(line)
                if preview and line.kind in (model.PRIVMSG, model.ACTION, model.NOTICE):
                    self._previews(line, w)
        # keep the view bounded
        if self.tb.get_line_count() > 6000:
            self.tb.delete(self.tb.get_start_iter(), self.tb.get_iter_at_line(1000)[1])
        if scroll and at_end:
            GLib.idle_add(self.scroll_to_end)

    def _stamp(self, when):
        s = self.app.settings
        if not s.get("show_timestamps"):
            return ""
        return time.strftime(s.get("timestamp_format") or "%H:%M", time.localtime(when)) + "  "

    def _write(self, line):
        """Write one line where the insertion point is; returns the indent of its text."""
        tt = self.tb.get_tag_table()
        start_off = self._here().get_offset()
        parts = []

        def pre(text, *tags, scale=1, bold=False, italic=False):
            self._insert(text, *tags)
            parts.append((text, scale, bold, italic))
        stamp = self._stamp(line.time)
        if stamp:
            pre(stamp, tt.lookup("time"), scale=0.9)
        k = line.kind
        if k == model.PRIVMSG:
            pre(line.nick, self.nick_tag(line.nick, line.self), bold=True)
            pre("  ")
            self._insert_text(line.text)
        elif k == model.ACTION:
            act = tt.lookup("action")
            pre("• ", act, italic=True)
            pre(line.nick, self.nick_tag(line.nick, line.self), act, bold=True, italic=True)
            pre(" ", act, italic=True)
            self._insert_text(line.text, (act,))
        elif k == model.NOTICE:
            n = tt.lookup("notice")
            pre("-", n, italic=True)
            if line.nick:
                pre(line.nick, self.nick_tag(line.nick, line.self), n, bold=True, italic=True)
            pre("-  ", n, italic=True)
            self._insert_text(line.text, (n,))
        elif k == model.ERROR:
            pre("⚠  ", tt.lookup("error"), bold=True)
            self._insert(protocol.strip(line.text), tt.lookup("error"))
        elif k == model.MOTD:
            self._insert_text(line.text, (tt.lookup("motd"),))
        elif k in EVENT_SYMBOL:
            pre(EVENT_SYMBOL[k] + "  ", tt.lookup("event"), scale=0.95)
            self._insert_text(line.text, (tt.lookup("event"),))
        else:
            self._insert_text(line.text, (tt.lookup("event"),))
        w = self._width(parts)
        a, b = self.tb.get_iter_at_offset(start_off), self._here()
        self.tb.apply_tag(self.indent_tag(w), a, b)
        if line.highlight:
            self.tb.apply_tag(tt.lookup("hl"), a, b)
            self.hl_marks[id(line)] = self.tb.create_mark(None, a, True)
        return w

    def show_line(self, line):
        """Scroll a mention into view."""
        mark = self.hl_marks.get(id(line))
        if mark is None or mark.get_deleted():
            return False
        self.stick = False
        self.view.scroll_to_mark(mark, 0, True, 0, 0.3)
        return True

    def _draw_fold(self, fold):
        """(Re)write a fold in place: one line if it holds one event, else a summary that opens."""
        tb = self.tb
        tb.delete(tb.get_iter_at_mark(fold.start), tb.get_iter_at_mark(fold.end))
        self._ins = tb.create_mark(None, tb.get_iter_at_mark(fold.start), False)
        try:
            if len(fold.lines) == 1:
                self._write(fold.lines[0])
            else:
                tt = tb.get_tag_table()
                start_off = self._here().get_offset()
                stamp = self._stamp(fold.lines[0].time)
                if stamp:
                    self._insert(stamp, tt.lookup("time"))
                sign = "⊖" if fold.open else "⊕"
                self._insert(sign, tt.lookup("link"))
                self._insert("  ")
                sign += "  "
                self._insert(fold_summary(fold.lines), tt.lookup("event"))
                w = self._width([(stamp, 0.9, False, False), (sign, 1, False, False)])
                a = tb.get_iter_at_offset(start_off)
                tb.apply_tag(fold.tag, a, self._here())
                tb.apply_tag(self.indent_tag(w), a, self._here())
                if fold.open:
                    for line in fold.lines:
                        self._insert("\n")
                        self._write(line)
            tb.move_mark(fold.end, self._here())
        finally:
            tb.delete_mark(self._ins)
            self._ins = None

    def _toggle_fold(self, fold):
        if fold.start.get_deleted() or not fold.lines:
            return
        fold.open = not fold.open
        self._draw_fold(fold)

    # ------------------------------------------------------------ previews
    def _previews(self, line, indent=0):
        s = self.app.settings
        pics, links = s.get("image_previews"), s.get("link_previews")
        if not (pics or links):
            return
        urls = [u for _a, _b, u in find_urls(protocol.strip(line.text))][:3]
        if not urls:
            return
        mark = self.tb.create_mark(None, self.tb.get_end_iter(), True)
        mark.indent = indent
        for url in urls:
            want = "link" if links else ("image" if pics and is_image_url(url) else None)
            if want:
                self.app.previews.get(url, want, lambda res, u=url: self._show_preview(mark, u, res))

    def _show_preview(self, mark, url, res):
        if not res or mark.get_deleted() or self.tb.get_mark("end") is None:
            return
        if res["kind"] == "image" and not self.app.settings.get("image_previews"):
            return
        w = preview_widget(self.get_root(), url, res)
        if w is None:
            return
        it = self.tb.get_iter_at_mark(mark)
        self.tb.insert(it, "\n")
        start_off = it.get_offset()
        anchor = self.tb.create_child_anchor(it)
        self.view.add_child_at_anchor(w, anchor)
        self.tb.apply_tag(self.indent_tag(getattr(mark, "indent", 0), first=False),
                          self.tb.get_iter_at_offset(start_off), it)
        self.tb.move_mark(mark, it)

    def scroll_to_end(self, *a):
        """Straight to the bottom, without scroll_to_mark: that one animates towards a guess of
        where the end is, and the guess changes while the lines are measured, so the text
        danced up and down (and could lose hold of the end)."""
        adj = self.get_vadjustment()
        self._auto = True
        adj.set_value(adj.get_upper() - adj.get_page_size())
        self._auto = False
        self.stick = True
        return False

    def _on_wheel(self, ctrl, dx, dy):
        if dy < 0:
            self.stick = False
        return False

    def _on_scroll(self, adj):
        value, upper = adj.get_value(), adj.get_upper()
        last_value, last_upper = self._last
        self._last = (value, upper)
        if getattr(self, "_auto", False):
            return
        if value < last_value - 0.5 and upper == last_upper:
            # moved up while the text stayed as long: the user did (scrollbar, keys)
            self.stick = False
        elif value >= upper - adj.get_page_size() - 24 and not getattr(self, "_pending", False):
            self.stick = True

    def _on_adj_changed(self, adj):
        if self.stick and not getattr(self, "_pending", False):
            self._pending = True

            def go():
                self._pending = False
                if self.stick:
                    self.scroll_to_end()
                return False
            GLib.idle_add(go)

    def page(self, direction):
        adj = self.get_vadjustment()
        adj.set_value(adj.get_value() + direction * adj.get_page_size() * 0.9)

    # ------------------------------------------------------------ links
    def _tag_at(self, x, y, attr):
        bx, by = self.view.window_to_buffer_coords(Gtk.TextWindowType.WIDGET, int(x), int(y))
        ok, it = self.view.get_iter_at_location(bx, by)
        if not ok:
            return None
        for tag in it.get_tags():
            got = getattr(tag, attr, None)
            if got:
                return got
        return None

    def _on_click(self, gesture, n, x, y):
        if self.tb.get_has_selection():
            return
        url = self._tag_at(x, y, "url")
        if url:
            Gtk.UriLauncher.new(url).launch(self.get_root(), None, None, None)
            return
        fold = self._tag_at(x, y, "fold")
        if fold:
            self._toggle_fold(fold)

    def _on_motion(self, ctrl, x, y):
        hit = self._tag_at(x, y, "url") or self._tag_at(x, y, "fold")
        self.view.set_cursor(Gdk.Cursor.new_from_name("pointer" if hit else "text"))


PREVIEW_BACKLOG = 30
PIC_W, PIC_H = 360, 240


def _open(widget, url):
    Gtk.UriLauncher.new(url).launch(widget.get_root(), None, None, None)


def _picture(pb, max_w, max_h):
    k = min(1.0, max_w / pb.get_width(), max_h / pb.get_height())
    pic = Gtk.Picture.new_for_paintable(Gdk.Texture.new_for_pixbuf(pb))
    pic.set_can_shrink(True)
    pic.set_content_fit(Gtk.ContentFit.COVER)
    pic.set_size_request(max(1, int(pb.get_width() * k)), max(1, int(pb.get_height() * k)))
    return pic


def preview_widget(root, url, res):
    """A picture, or a card with the page's title, summary and picture; a click opens the link."""
    btn = Gtk.Button(tooltip_text=url, halign=Gtk.Align.START, margin_top=4, margin_bottom=4)
    btn.add_css_class("balloon-preview")
    btn.connect("clicked", lambda b: _open(b, url))
    if res["kind"] == "image":
        if not res.get("pixbuf"):
            return None
        btn.add_css_class("flat")
        pic = _picture(res["pixbuf"], PIC_W, PIC_H)
        pic.add_css_class("balloon-preview-picture")
        btn.set_child(pic)
        return btn
    btn.add_css_class("card")
    box = Gtk.Box(spacing=12, margin_top=8, margin_bottom=8, margin_start=8, margin_end=12)
    if res.get("pixbuf"):
        pb = res["pixbuf"]
        pic = Gtk.Picture.new_for_paintable(Gdk.Texture.new_for_pixbuf(pb))
        pic.set_content_fit(Gtk.ContentFit.COVER)
        pic.set_size_request(96, 72)
        pic.set_valign(Gtk.Align.START)
        pic.add_css_class("balloon-preview-picture")
        box.append(pic)
    col = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2, valign=Gtk.Align.CENTER)
    site = Gtk.Label(label=res.get("site") or "", xalign=0, ellipsize=Pango.EllipsizeMode.END)
    site.add_css_class("caption")
    site.add_css_class("dim-label")
    col.append(site)
    if res.get("title"):
        t = Gtk.Label(label=res["title"], xalign=0, wrap=True, lines=2, ellipsize=Pango.EllipsizeMode.END,
                      max_width_chars=60, width_chars=40)
        t.add_css_class("heading")
        col.append(t)
    if res.get("description"):
        d = Gtk.Label(label=res["description"], xalign=0, wrap=True, lines=3, ellipsize=Pango.EllipsizeMode.END,
                      max_width_chars=60, width_chars=40)
        d.add_css_class("caption")
        col.append(d)
    box.append(col)
    btn.set_child(box)
    return btn
