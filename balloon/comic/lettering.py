"""Balloon lettering: Comic Relief (SIL OFL). The core measures and draws it; GTK knows it too,
for the font chooser."""
import ctypes
import ctypes.util
import os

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


class Fonts:
    """The comic's lettering setting: a family and a size (the core measures and draws it)."""

    def __init__(self, family="Comic Relief", size=11.0):
        self.family, self.base = family, size
