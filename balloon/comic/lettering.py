"""Balloon lettering: Comic Relief (SIL OFL), measured and drawn with Pango.

Layout happens in panel units; hinting is off so a line has the same width
at every zoom level and the comic looks the same in every window size."""
import ctypes
import ctypes.util
import os

import cairo
import gi

gi.require_version("Pango", "1.0")
gi.require_version("PangoCairo", "1.0")
from gi.repository import Pango, PangoCairo  # noqa: E402

FONTS = os.path.join(os.path.dirname(os.path.dirname(__file__)), "data", "fonts")
_registered = False


def register_fonts():
    """Make the bundled fonts known to fontconfig (and so to GTK and Pango)."""
    global _registered
    if _registered:
        return
    _registered = True
    try:
        fc = ctypes.CDLL(ctypes.util.find_library("fontconfig") or "libfontconfig.so.1")
        fc.FcConfigAppFontAddFile.argtypes = [ctypes.c_void_p, ctypes.c_char_p]
        for fn in sorted(os.listdir(FONTS)):
            if fn.endswith((".ttf", ".otf")):
                fc.FcConfigAppFontAddFile(None, os.path.join(FONTS, fn).encode())
    except OSError:
        pass


class Style:
    """A lettering style; sizes in panel units."""

    def __init__(self, family, size, bold=False, italic=False, line=None):
        register_fonts()
        self.desc = Pango.FontDescription.from_string(family)
        self.desc.set_absolute_size(size * Pango.SCALE)
        if bold:
            self.desc.set_weight(Pango.Weight.BOLD)
        if italic:
            self.desc.set_style(Pango.Style.ITALIC)
        self.size = size
        self.line_h = line or round(size * 1.05)
        self._cache = {}

    def width(self, text):
        w = self._cache.get(text)
        if w is None:
            lay = _layout()
            lay.set_font_description(self.desc)
            lay.set_text(text, -1)
            w = lay.get_extents()[1].width / Pango.SCALE
            if len(self._cache) > 5000:
                self._cache.clear()
            self._cache[text] = w
        return w

    def draw(self, cr, text, x, y, rgb=(0, 0, 0)):
        """Draw one line with the top of its line box at y."""
        lay = PangoCairo.create_layout(cr)
        _setup(lay.get_context())
        lay.set_font_description(self.desc)
        lay.set_text(text, -1)
        base = lay.get_baseline() / Pango.SCALE
        ink_h = self.size * 0.80                    # cap height-ish: centre in the line box
        cr.set_source_rgb(*rgb)
        cr.move_to(x, y + (self.line_h - ink_h) / 2 + ink_h - base)
        PangoCairo.show_layout(cr, lay)


_ctx = None


def _setup(ctx):
    fo = cairo.FontOptions()
    fo.set_hint_metrics(cairo.HINT_METRICS_OFF)
    fo.set_hint_style(cairo.HINT_STYLE_NONE)
    fo.set_antialias(cairo.ANTIALIAS_GRAY)
    PangoCairo.context_set_font_options(ctx, fo)
    ctx.set_round_glyph_positions(False)


def _layout():
    global _ctx
    if _ctx is None:
        fm = PangoCairo.FontMap.new()
        _ctx = fm.create_context()
        _setup(_ctx)
    return Pango.Layout.new(_ctx)


class Fonts:
    """The comic's styles for a family/size setting."""

    def __init__(self, family="Comic Relief", size=11.0):
        self.family, self.base = family, size
        self.balloon = Style(family, size)
        self.whisper = Style(family, size, italic=True)
        self.bold = Style(family, size, bold=True)
        self.title = Style(family, size * 1.6, bold=True, line=round(size * 1.75))
        self.star = Style(family, size, bold=True, line=round(size * 1.1))
        self.small = Style(family, size * 0.8, line=round(size * 0.9))

    def for_kind(self, kind):
        return self.whisper if kind == "whisper" else self.bold if kind == "shout" else self.balloon
