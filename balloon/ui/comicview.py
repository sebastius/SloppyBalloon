"""The comic view of a buffer: its panels in rows that fill the window width."""
import math

import cairo
from gi.repository import Adw, Gdk, GLib, Gtk

from ..comic.engine import G
from ..i18n import _

GAP = 14
MIN_PANEL = 200   # Comic Chat: MINUNITPANELWIDTH, 2.3 inch


class ComicView(Gtk.Overlay):
    def __init__(self, app, buf):
        super().__init__()
        self.app, self.buf = app, buf
        # the area is as big as the window; scrolling is ours (a widget as tall as the
        # whole comic would exceed texture limits)
        self.adj = Gtk.Adjustment()
        box = Gtk.Box(vexpand=True, hexpand=True)
        self.area = Gtk.DrawingArea(hexpand=True, vexpand=True)
        self.area.set_draw_func(self._draw)
        self.area.connect("resize", self._on_resize)
        box.append(self.area)
        self.scrollbar = Gtk.Scrollbar(orientation=Gtk.Orientation.VERTICAL, adjustment=self.adj)
        box.append(self.scrollbar)
        self.set_child(box)
        sc = Gtk.EventControllerScroll(flags=Gtk.EventControllerScrollFlags.VERTICAL |
                                       Gtk.EventControllerScrollFlags.KINETIC)
        sc.connect("scroll", self._on_wheel)
        self.area.add_controller(sc)
        click = Gtk.GestureClick()
        click.connect("released", self._on_click)
        self.area.add_controller(click)
        motion = Gtk.EventControllerMotion()
        motion.connect("motion", lambda c, x, y: self.area.set_cursor(
            Gdk.Cursor.new_from_name("pointer" if self.link_at(x, y) else "default")))
        self.area.add_controller(motion)
        self.height = 0
        self.empty = Adw.StatusPage(icon_name="balloon-symbolic", title=_("No comic yet"),
                                    description=_("When people talk here, it becomes a comic strip."))
        self.empty.add_css_class("compact")
        self.empty.set_can_target(False)
        self.add_overlay(self.empty)
        self.cache = {}
        self.cols = 1
        self.pw = 300.0
        self.width = 0
        self.stick = True
        self.adj.connect("value-changed", self._on_scroll)
        self.renderer = None
        self.hid = None
        self.clear_hid = buf.connect("cleared", lambda b: self.restyle())
        self.attach()

    def attach(self):
        comic = self.buf.comic
        if comic and self.hid is None:
            self.hid = comic.listeners.append(self._on_panel) or True
        self.restyle()

    def destroy_view(self):
        self.buf.disconnect(self.clear_hid)
        if self.buf.comic and self._on_panel in self.buf.comic.listeners:
            self.buf.comic.listeners.remove(self._on_panel)

    def restyle(self):
        self.renderer = self.app.renderer_for(self.buf)
        self.cache.clear()
        self._relayout()
        self.area.queue_draw()

    def panels(self):
        return self.buf.comic.panels if self.buf.comic else []

    # ------------------------------------------------------------ geometry
    def _on_resize(self, area, w, h):
        self.width, self.height = w, h
        self._relayout()

    def _on_wheel(self, ctrl, dx, dy):
        unit = ctrl.get_unit() if hasattr(ctrl, "get_unit") else None
        step = dy if unit is not None and unit.value_nick == "surface" else dy * 60
        self.adj.set_value(max(0, min(self.adj.get_upper() - self.adj.get_page_size(), self.adj.get_value() + step)))
        return True

    def _relayout(self):
        # Comic Chat's CPageView::GetProspectivePanelWidth: n square panels fill the width,
        # then shrink so that a whole number of rows fits the height
        w, h = self.width or 900, self.height or 700
        cols = max(1, int(self.app.settings.get("comic_panels_per_row") or 2))
        while True:
            pw = (w - GAP * (cols + 1)) / cols
            rows_fit = max(1, math.ceil((h - GAP) / (pw + GAP)))
            pw = min(pw, (h - GAP * (rows_fit + 1)) / rows_fit)
            if pw >= MIN_PANEL or cols == 1:
                break
            cols -= 1
        self.cols, self.pw = cols, max(80.0, pw)
        n = len(self.panels())
        self.empty.set_visible(n == 0)
        rows = (n + cols - 1) // cols
        self.ph = self.pw * G.PH / G.PW
        total = rows * (self.ph + GAP) + GAP
        page = max(1, self.height)
        stick = self.stick
        self.adj.configure(min(self.adj.get_value(), max(0, total - page)), 0, max(total, page), 40, page * 0.9, page)
        self.scrollbar.set_visible(total > page)
        if stick:
            self.adj.set_value(max(0, total - page))
        self.x0 = (w - (cols * self.pw + (cols - 1) * GAP)) / 2

    def rect(self, i):
        r, c = divmod(i, self.cols)
        return self.x0 + c * (self.pw + GAP), GAP + r * (self.ph + GAP)

    # ------------------------------------------------------------ links
    def link_at(self, x, y):
        """The link or picture under (x, y) in the area, or None."""
        y += self.adj.get_value()
        for i, p in enumerate(self.panels()):
            px, py = self.rect(i)
            if px <= x < px + self.pw and py <= y < py + self.ph:
                u, v = (x - px) * G.PW / self.pw, (y - py) * G.PH / self.ph
                for lx, ly, lw, lh, url in getattr(p, "links", ()):
                    if lx - 2 <= u <= lx + lw + 2 and ly - 2 <= v <= ly + lh + 2:
                        return url
                return None
        return None

    def _on_click(self, gesture, n, x, y):
        url = self.link_at(x, y)
        if url:
            Gtk.UriLauncher.new(url).launch(self.get_root(), None, None, None)

    # ------------------------------------------------------------ updates
    def _on_panel(self, panel, new):
        if new:
            self._relayout()
        self.area.queue_draw()
        if self.stick:
            GLib.idle_add(self.scroll_to_end)

    def show_panel(self, seq):
        for i, p in enumerate(self.panels()):
            if p.seq == seq:
                self.stick = False
                _x, y = self.rect(i)
                top = max(0, min(self.adj.get_upper() - self.adj.get_page_size(), y - GAP))
                self.adj.set_value(top)
                self.stick = self.adj.get_value() >= self.adj.get_upper() - self.adj.get_page_size() - 24
                return True
        return False

    def scroll_to_end(self, *a):
        self.adj.set_value(self.adj.get_upper() - self.adj.get_page_size())
        self.stick = True
        return False

    def _on_scroll(self, adj):
        self.stick = adj.get_value() >= adj.get_upper() - adj.get_page_size() - 24
        self.area.queue_draw()

    def page(self, direction):
        self.adj.set_value(self.adj.get_value() + direction * (self.ph + GAP))

    # ------------------------------------------------------------ drawing
    def _surface(self, p, scale):
        key = p.seq
        w, h = int(round(self.pw * scale)), int(round(self.ph * scale))
        hit = self.cache.get(key)
        if hit and hit[0] == (p.rev, w, h, id(p)):
            return hit[1]
        s = cairo.ImageSurface(cairo.FORMAT_ARGB32, w, h)
        cr = cairo.Context(s)
        cr.scale(w / G.PW, h / G.PH)
        try:
            self.renderer.draw_panel(cr, p)
        except Exception:
            import traceback
            traceback.print_exc()
        self.cache[key] = ((p.rev, w, h, id(p)), s)
        if len(self.cache) > 200:
            for k in list(self.cache)[:50]:
                del self.cache[k]
        return s

    def _draw(self, area, cr, width, height):
        th = self.app.comic_theme()
        dark = Adw.StyleManager.get_default().get_dark()
        cr.set_source_rgb(*(th["page_dark"] if dark else th["page_light"]))
        cr.paint()
        panels = self.panels()
        if not panels:
            return
        scale = self.get_scale_factor() or 1
        y0 = self.adj.get_value()
        y1 = y0 + height
        for i, p in enumerate(panels):
            x, y = self.rect(i)
            if y + self.ph < y0 - 2 or y > y1 + 2:
                continue
            s = self._surface(p, scale)
            cr.save()
            # soft shadow
            cr.set_source_rgba(0, 0, 0, 0.18 if not dark else 0.4)
            cr.rectangle(x + 3, y - y0 + 4, self.pw, self.ph)
            cr.fill()
            cr.translate(x, y - y0)
            cr.scale(1 / scale, 1 / scale)
            cr.set_source_surface(s, 0, 0)
            cr.paint()
            cr.restore()
