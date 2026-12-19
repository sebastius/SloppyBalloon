"""The characters and backgrounds: vector parts (SVG, made by tools/vectorize_art.py from the
Comic Chat .avb files), which the core composes and draws. This names them for the app."""
import os

ART = os.path.join(os.path.dirname(os.path.dirname(__file__)), "data", "art")


class Library:
    def __init__(self, core):
        self.names = list(core.names())
        self.backgrounds = list(core.backgrounds())
        self.default_background = core.default_background()


_lib = None


def library():
    global _lib
    if _lib is None:
        from .engine import art_library
        _lib = Library(art_library())
    return _lib
