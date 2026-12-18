"""The characters and backgrounds: vector parts (SVG, made by tools/vectorize_art.py
from the Comic Chat .avb files) composited the way Comic Chat did it: a face and a
torso (or one body) per pose, each with a white aura drawn under all parts."""
import math
import os

import cairo
import gi

gi.require_version("Rsvg", "2.0")
gi.require_version("GdkPixbuf", "2.0")
from gi.repository import GdkPixbuf, Gdk, Rsvg  # noqa: E402

ART = os.path.join(os.path.dirname(os.path.dirname(__file__)), "data", "art")

EMOS = ["neutral", "happy", "laugh", "sad", "angry", "surprised", "wink", "bored"]
GESTS = ["none", "wave", "self", "point", "shrug", "armsup"]
EMO_FALLBACK = {"laugh": ["happy"], "wink": ["happy"], "bored": ["sad"], "angry": ["surprised"]}


class Part:
    """One SVG layer (face, torso or body) placed in the character's frame."""

    def __init__(self, path, x, y, fx=None, hy=None):
        self.path = path
        self.x, self.y = x, y
        self._h = self._aura = None
        self.w, self.h = self.handle().get_intrinsic_size_in_pixels()[1:]
        self.fx = fx if fx is not None else x + self.w / 2
        self.hy = hy if hy is not None else y + self.h / 2
        self._cache = {}

    def handle(self):
        if self._h is None:
            self._h = Rsvg.Handle.new_from_file(self.path)
        return self._h

    def aura_handle(self):
        if self._aura is None:
            ap = self.path[:-4] + "_aura.svg"
            self._aura = Rsvg.Handle.new_from_file(ap) if os.path.exists(ap) else False
        return self._aura

    def surface(self, pw, ph, aura):
        """The layer rendered at pw x ph device pixels (cached)."""
        key = (pw, ph, aura)
        s = self._cache.get(key)
        if s is None:
            h = self.aura_handle() if aura else self.handle()
            s = cairo.ImageSurface(cairo.FORMAT_ARGB32, max(1, pw), max(1, ph))
            if h:
                cr = cairo.Context(s)
                r = Rsvg.Rectangle()
                r.x, r.y, r.width, r.height = 0, 0, pw, ph
                h.render_document(cr, r)
            if len(self._cache) > 24:
                self._cache.clear()
            self._cache[key] = s
        return s


class Pose:
    def __init__(self, ch, parts, fx, hy):
        self.ch, self.parts, self.face_x, self.head_y = ch, parts, fx, hy


class Character:
    def __init__(self, name, folder):
        self.name = name
        self.folder = folder
        self.simple, self.torsofirst = True, True
        self.faces, self.torsos, self.bodies = {}, {}, {}
        for line in open(os.path.join(folder, "parts.txt")):
            f = line.split()
            if not f:
                continue
            if f[0] == "simple":
                self.simple = f[1] == "1"
            elif f[0] == "torsofirst":
                self.torsofirst = f[1] == "1"
            elif f[0] in ("face", "torso", "body"):
                svg = os.path.join(folder, f[2] + ".svg")
                if not os.path.exists(svg):
                    continue
                x, y = int(f[3]), int(f[4])
                fx, hy = (int(f[5]), int(f[6])) if len(f) >= 7 else (None, None)
                {"face": self.faces, "torso": self.torsos, "body": self.bodies}[f[0]][f[1].lower()] = \
                    Part(svg, x, y, fx, hy)
        if self.simple:
            n = [self.bodies.get("neutral") or next(iter(self.bodies.values()))]
        else:
            n = [self.faces["neutral"], self.torsos["neutral"]]
        x0 = min(p.x for p in n)
        y0 = min(p.y for p in n)
        x1 = max(p.x + p.w for p in n)
        y1 = max(p.y + p.h for p in n)
        self.box = (x0, y0, x1 - x0, y1 - y0)      # the neutral pose: sets the scale
        icon = os.path.join(folder, "_icon.svg")
        self.icon = icon if os.path.exists(icon) else None

    def _face(self, emo, table):
        for name in [emo] + EMO_FALLBACK.get(emo, []) + ["neutral"]:
            if name in table:
                return table[name]
        return next(iter(table.values()))

    def resolve(self, emo, gest, gest_first):
        """Comic Chat's GetBodyFromEmotion: the stronger rule that has a picture wins."""
        if self.simple:
            a = self.bodies.get(gest) if gest != "none" else None
            b = self.bodies.get(emo) if emo != "neutral" else None
            if not b and emo != "neutral":
                for alt in EMO_FALLBACK.get(emo, []):
                    b = b or self.bodies.get(alt)
            body = (a or b) if gest_first else (b or a)
            body = body or self.bodies.get("neutral") or next(iter(self.bodies.values()))
            return Pose(self, [body], body.fx, body.hy)
        face = self._face(emo, self.faces)
        tg = self.torsos.get(gest) if gest != "none" else None
        te = self.torsos.get(emo) if emo != "neutral" else None
        torso = (tg or te) if gest_first else (te or tg)
        torso = torso or self.torsos["neutral"]
        parts = [torso, face] if self.torsofirst else [face, torso]
        return Pose(self, parts, face.fx, face.hy)


def draw_pose(cr, pose, x, y, w, h, mirror):
    """Draw pose with the neutral box mapped to (x, y, w, h) in user space:
    first all auras, then the parts. Parts are rasterised at device resolution."""
    box = pose.ch.box
    sx, sy = w / box[2], h / box[3]
    dev = cr.get_matrix()
    k = math.hypot(dev.xx, dev.yx) or 1.0          # user -> device scale
    rects = []
    for p in pose.parts:
        l, r = (p.x - box[0]) * sx, (p.x + p.w - box[0]) * sx
        if mirror:
            l, r = w - r, w - l
        t, b = (p.y - box[1]) * sy, (p.y + p.h - box[1]) * sy
        rects.append((p, x + l, y + t, r - l, b - t))
    for layer in (True, False):
        for p, px, py, pw, ph in rects:
            dw, dh = max(1, round(pw * k)), max(1, round(ph * k))
            s = p.surface(dw, dh, layer)
            cr.save()
            cr.translate(px, py)
            cr.scale(pw / dw, ph / dh)
            if mirror:
                cr.translate(dw, 0)
                cr.scale(-1, 1)
            cr.set_source_surface(s, 0, 0)
            cr.get_source().set_filter(cairo.FILTER_GOOD)
            cr.paint()
            cr.restore()


class Background:
    def __init__(self, name, path):
        self.name, self.path = name, path
        self._s = None
        self._grey = None

    @property
    def grey(self):
        """True for black-and-white line art, which a dark strip can print in negative."""
        if self._grey is None:
            pb = GdkPixbuf.Pixbuf.new_from_file(self.path)
            d, n, st = pb.get_pixels(), pb.get_n_channels(), pb.get_rowstride()
            sat = 0
            for y in range(0, pb.get_height(), 9):
                for x in range(0, pb.get_width(), 9):
                    i = y * st + x * n
                    sat = max(sat, max(d[i], d[i + 1], d[i + 2]) - min(d[i], d[i + 1], d[i + 2]))
            self._grey = sat < 24
        return self._grey

    def surface(self):
        if self._s is None:
            pb = GdkPixbuf.Pixbuf.new_from_file(self.path)
            self._s = Gdk.cairo_surface_create_from_pixbuf(pb, 1, None) if hasattr(Gdk, "cairo_surface_create_from_pixbuf") \
                else _pixbuf_surface(pb)
        return self._s


def _pixbuf_surface(pb):
    s = cairo.ImageSurface(cairo.FORMAT_ARGB32, pb.get_width(), pb.get_height())
    cr = cairo.Context(s)
    Gdk.cairo_set_source_pixbuf(cr, pb, 0, 0)
    cr.paint()
    return s


class Library:
    def __init__(self, root=ART):
        self.chars = {}
        cdir = os.path.join(root, "characters")
        for n in sorted(os.listdir(cdir)):
            if os.path.exists(os.path.join(cdir, n, "parts.txt")):
                self.chars[n] = None            # loaded on first use
        self.cdir = cdir
        self.backgrounds = {}
        bdir = os.path.join(root, "backgrounds")
        for fn in sorted(os.listdir(bdir)):
            if fn.endswith(".png"):
                self.backgrounds[fn[:-4]] = Background(fn[:-4], os.path.join(bdir, fn))
        try:
            self.default_background = open(os.path.join(root, "background.txt")).read().strip()
        except OSError:
            self.default_background = next(iter(self.backgrounds))

    @property
    def names(self):
        return list(self.chars)

    def char(self, name):
        if name not in self.chars:
            name = self.names[0]
        c = self.chars[name]
        if c is None:
            c = self.chars[name] = Character(name, os.path.join(self.cdir, name))
        return c

    def icon_pose(self, name):
        c = self.char(name)
        return c.resolve("neutral", "none", False)


_lib = None


def library():
    global _lib
    if _lib is None:
        _lib = Library()
    return _lib
