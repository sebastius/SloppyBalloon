"""Draws comic panels: the shared core draws them (balloon_core's ComicRenderer); this keeps the
app's settings for it (lettering, colours, background, name tags) and makes Cairo surfaces of
what it draws, for the comic view and the portraits."""
import cairo

from . import art
from .engine import G, art_library
from .lettering import Fonts
from ..i18n import _ as tr
from ..irc.protocol import _core


class Theme:
    def __init__(self, ink=(0, 0, 0), paper=(1, 1, 1), page=(0.93, 0.93, 0.93), tag=(0.35, 0.35, 0.35),
                 invert=False):
        """invert: a dark strip (light ink on dark paper); the art's lightness is turned
        around, its hues are kept."""
        self.ink, self.paper, self.page, self.tag, self.invert = ink, paper, page, tag, invert

    def core(self):
        return _core.ComicTheme(ink=[float(v) for v in self.ink], paper=[float(v) for v in self.paper],
                                tag=[float(v) for v in self.tag], invert=self.invert)


def _surface(d):
    """A drawing of the core's as a Cairo surface (its bytes are Cairo's ARGB32)."""
    data = bytearray(d.bgra)
    return cairo.ImageSurface.create_for_data(data, cairo.FORMAT_ARGB32, d.width, d.height, d.width * 4)


def _picture(pb):
    """A GdkPixbuf as the core's picture (RGBA)."""
    if not pb.get_has_alpha():
        pb = pb.add_alpha(False, 0, 0, 0)
    w, h, stride = pb.get_width(), pb.get_height(), pb.get_rowstride()
    px = pb.get_pixels()
    rgba = px if stride == w * 4 else b"".join(px[y * stride:y * stride + w * 4] for y in range(h))
    return _core.Picture(width=w, height=h, rgba=bytes(rgba))


class Renderer:
    def __init__(self, fonts=None, library=None, background=None, theme=None, name_tags=True):
        self.fonts = fonts or Fonts()
        self.lib = library or art.library()
        self.background = background or self.lib.default_background
        self.theme = theme or Theme()
        self.name_tags = name_tags
        # picture(url, panel) -> GdkPixbuf, None while it loads, False if there is none; set by
        # the app
        self.picture = None
        self._core = None
        self._key = None
        self._pics = {}

    def core(self):
        th = self.theme
        key = (self.fonts.family, self.fonts.base, tuple(th.ink), tuple(th.paper), tuple(th.tag), th.invert,
               self.background, self.name_tags)
        if key != self._key:
            words = _core.ComicWords(starring=tr("Starring"), shares=tr("{nick} shares:"),
                                     loading=tr("Loading picture…") if self.picture else "",
                                     no_picture=tr("No picture") if self.picture else "")
            self._core = _core.ComicRenderer(art_library(), self.fonts.family, float(self.fonts.base), th.core(),
                                             self.background, self.name_tags, words)
            self._key = key
        return self._core

    def surface(self, p, w, h):
        """p drawn at w x h pixels; sets p.links (in panel units) for clicks."""
        pic, loading = None, False
        if p.kind == "image" and self.picture:
            pb = self.picture(p.url, p)
            loading = pb is None
            if pb:
                pic = self._pics.get(id(pb))
                if pic is None or pic[0] is not pb:
                    if len(self._pics) > 16:
                        self._pics.clear()
                    pic = self._pics[id(pb)] = (pb, _picture(pb))
                pic = pic[1]
        d = self.core().panel(p.rec, w, h, pic, loading)
        p.links = [(lk.x, lk.y, lk.w, lk.h, lk.url) for lk in d.links]
        return _surface(d)

    def draw_panel(self, cr, p):
        """Draw p into (0, 0, PW, PH) of the current user space."""
        m = cr.get_matrix()
        sx, sy = abs(m.xx) or 1, abs(m.yy) or 1
        w, h = max(1, round(G.PW * sx)), max(1, round(G.PH * sy))
        s = self.surface(p, w, h)
        cr.save()
        cr.scale(G.PW / w, G.PH / h)
        cr.set_source_surface(s, 0, 0)
        cr.paint()
        cr.restore()

    def draw_icon(self, cr, look, x, y, size):
        """A character's portrait in a box of size at (x, y)."""
        m = cr.get_matrix()
        k = abs(m.xx) or 1
        px = max(1, round((size + 1) * k))
        d = self.core().portrait(look, px, px, float(k))
        s = _surface(d)
        cr.save()
        cr.translate(x - 0.5, y - 0.5)
        cr.scale(1 / k, 1 / k)
        cr.set_source_surface(s, 0, 0)
        cr.paint()
        cr.restore()
