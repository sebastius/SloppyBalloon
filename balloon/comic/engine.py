"""The comic engine is the shared core's (core/src/comic/): which character everyone is,
per message a mood and a balloon, and the panels they go in. This puts the GTK app's face on
it: the panels as balloon.comic.engine.Panel objects for the renderer and the comic view, and
the cast with its listeners."""
import re
import weakref
from dataclasses import dataclass, field
from urllib.parse import urlparse

from ..irc.protocol import _core
from . import art

# ---------------------------------------------------------------- geometry (panel units)


class Geom:
    PW, PH = 252, 252
    BORDER = 2
    BAL_TOP = 6
    BAL_PAD_X, BAL_PAD_Y = 10, 6
    BAL_GAP = 4
    MAX_LINES = 7
    MAX_STARS = 9
    MAX_ACTORS = 4
    MAX_BALLOONS = 8

    @property
    def BAL_BOTTOM(self):
        return self.PH // 2 - 4

    @property
    def TEXT_MAX_W(self):
        return self.PW - 2 * self.BORDER - 2 * self.BAL_PAD_X - 8


G = Geom()

# ---------------------------------------------------------------- data (as the core has it)


@dataclass
class Actor:
    nick: str
    look: str
    emo: str = "neutral"
    gest: str = "none"
    gest_first: bool = False
    spoke: bool = False


@dataclass
class Balloon:
    kind: str            # say think shout whisper action caption
    actor: int           # -1 for captions
    lines: list
    w: float             # widest line
    links: list = field(default_factory=list)    # [(shown text, url)]
    hl: bool = False     # it mentions you


@dataclass
class Panel:
    seq: int
    kind: str = "normal"     # normal / title / image
    establishing: bool = False
    title: str = ""
    stars: list = field(default_factory=list)     # [(nick, look)]
    actors: list = field(default_factory=list)
    balloons: list = field(default_factory=list)
    last_speaker: int = -1
    rev: int = 0
    time: float = 0.0
    url: str = ""            # an image panel's picture
    nick: str = ""           # who shared it
    links: list = field(default_factory=list)    # [(x, y, w, h, url)] in panel units, set when drawn
    rec: object = None       # the core's panel, to draw


def _panel(p):
    return Panel(p.seq, p.kind, p.establishing, p.title, [(s.nick, s.look) for s in p.stars],
                 [Actor(a.nick, a.look, a.emo, a.gest, a.gest_first, a.spoke) for a in p.actors],
                 [Balloon(b.kind, b.actor, list(b.lines), b.w, [(lk.label, lk.url) for lk in b.links], b.hl)
                  for b in p.balloons],
                 p.last_speaker, p.rev, p.time, p.url, p.nick, rec=p)


_art = None


def art_library():
    """The core's view of the characters and backgrounds (one for all comics)."""
    global _art
    if _art is None:
        _art = _core.ArtLibrary(art.ART)
    return _art

# ---------------------------------------------------------------- looks (who is drawn as whom)


class _SelfNicks:
    def __init__(self, core):
        self.core = core

    def add(self, nick):
        self.core.add_self_nick(nick)

    def __contains__(self, nick):
        return self.core.is_self(nick)


class Cast:
    """Which character every nick appears as; shared by all channels."""

    def __init__(self, names, self_look=None):
        self.names = list(names)
        self.core = _core.Cast(self.names, self_look)
        self.self_nicks = _SelfNicks(self.core)
        self.listeners = []

    @property
    def self_look(self):
        return self.core.self_look()

    @self_look.setter
    def self_look(self, look):
        self.core.set_self_look(look)

    def is_self(self, nick):
        return self.core.is_self(nick)

    def look_for(self, nick):
        return self.core.look_for(nick)

    def set_look(self, nick, name):
        got = self.core.set_look(nick, name)
        if got:
            for f in self.listeners:
                f(nick, got)
        return got

    def rename(self, old, new):
        self.core.rename(old, new)


APPEARS = re.compile(r"^#\s*appears\s+as\s+([A-Za-z0-9_\-]+)\.?\s*$", re.I)


def appears_as(text):
    """Comic Chat's '# Appears as <name>.' announcement -> name, or None."""
    m = APPEARS.match(text.strip())
    return m.group(1).lower() if m else None

# ---------------------------------------------------------------- links (for the text view)


URL = re.compile(r"(?i)\b(?:https?://|www\.)[^\s<>\"'\x00-\x1f]+")
IMAGE_EXT = (".png", ".jpg", ".jpeg", ".gif", ".webp", ".avif", ".bmp")


def find_urls(text):
    """[(start, end, url)] of the web links in text, without trailing punctuation."""
    out = []
    for m in URL.finditer(text):
        u = m.group(0).rstrip(".,;:!?)]}'\"")
        if "(" in u and m.group(0).endswith(")"):
            u += ")"
        out.append((m.start(), m.start() + len(u), u if "://" in u else "https://" + u))
    return out


def is_image_url(url):
    return urlparse(url).path.lower().endswith(IMAGE_EXT)

# ---------------------------------------------------------------- the comic of one channel


class _Listener(_core.ComicListener):
    def __init__(self, comic):
        self.comic = weakref.ref(comic)

    def on_panel(self, panel, new):
        c = self.comic()
        if c is not None:
            c._from_core(panel, new)

    def is_member(self, nick):
        c = self.comic()
        return bool(c is not None and c.is_member(nick))


class Comic:
    MAX_PANELS = 600

    def __init__(self, cast, renderer, is_member=lambda n: False, extra_rules=True):
        self.cast = cast
        self.r = renderer          # its fonts are the lettering's
        self.is_member = is_member
        self.panels = []
        self.listeners = []        # f(panel, is_new)
        self._font = (renderer.fonts.family, renderer.fonts.base)
        self._extra = bool(extra_rules)
        self.core = _core.Comic(cast.core, art_library(), self._font[0], float(self._font[1]), self._extra,
                                _Listener(self))

    @property
    def extra(self):
        return self._extra

    @extra.setter
    def extra(self, on):
        self._extra = bool(on)
        self.core.set_extra_rules(self._extra)

    def _sync(self):
        f = (self.r.fonts.family, self.r.fonts.base)
        if f != self._font:
            self._font = f
            self.core.set_font(f[0], float(f[1]))

    def _from_core(self, rec, new):
        p = _panel(rec)
        if new or not self.panels:
            self.panels.append(p)
            if len(self.panels) > self.MAX_PANELS:
                del self.panels[0]
        else:
            for i in range(len(self.panels) - 1, -1, -1):
                if self.panels[i].seq == p.seq:
                    self.panels[i] = p
                    break
            else:
                self.panels.append(p)
        for f in self.listeners:
            f(p, new)

    def _changed(self, p, new):
        """Something only the app knows changed (a picture came): draw p again."""
        p.rev += 1
        for f in self.listeners:
            f(p, new)

    def current(self):
        return self.panels[-1] if self.panels else None

    def clear(self):
        self.core.clear()
        self.panels.clear()

    def relook(self, nick, look):
        self.core.relook(nick, look)

    def rename(self, old, new):
        self.core.rename(old, new)
        p = self.current()
        if p:
            for a in p.actors:
                if a.nick.lower() == old.lower():
                    a.nick = new

    def image(self, nick, url, when=0.0):
        self.core.image(nick, url, float(when or 0.0))

    def say(self, nick, raw, action=False, when=0.0, hl=False):
        self._sync()
        self.core.say(nick, raw, bool(action), float(when or 0.0), bool(hl))

    def event(self, text, when=0.0):
        self._sync()
        self.core.event(text, float(when or 0.0))

    def title(self, channel, nicks, when=0.0):
        self.core.title(channel, list(nicks), float(when or 0.0))
