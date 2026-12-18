"""Comic engine: chat lines -> comic panels, in the manner of Microsoft Comic Chat.

Per message an emotion, a gesture and a balloon type are derived from the text
with Comic Chat 2.5's rule table (textpose.cpp, chat.rc ID_RULE_*), plus the
same rules in Dutch. Speakers are placed in panels; a new panel starts when the
conversation flow or the space in the panel requires it (CUnitPanel).
Ported from the WHY2025 badge app (MIT)."""
import re
import unicodedata
from urllib.parse import urlparse
from dataclasses import dataclass, field

from . import hyph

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

# ---------------------------------------------------------------- data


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

    def copy(self):
        return Panel(self.seq, self.kind, self.establishing, self.title, list(self.stars),
                     [Actor(**vars(a)) for a in self.actors],
                     [Balloon(b.kind, b.actor, list(b.lines), b.w, list(b.links), b.hl) for b in self.balloons],
                     self.last_speaker, self.rev, self.time, self.url, self.nick)


# ---------------------------------------------------------------- looks (who is drawn as whom)


class Cast:
    """Which character every nick appears as; shared by all channels."""

    def __init__(self, names, self_look=None):
        self.names = list(names)
        self.looks = {}
        self.self_look = self_look or (self.names[0] if self.names else "")
        self.self_nicks = set()
        self.listeners = []

    def is_self(self, nick):
        return nick.lower() in self.self_nicks

    def look_for(self, nick):
        k = nick.lower()
        if k in self.self_nicks:
            return self.self_look
        if k in self.looks:
            return self.looks[k]
        h = 2166136261
        for c in k.encode():
            h = ((h ^ c) * 16777619) & 0xFFFFFFFF
        n = len(self.names)
        used = {}
        for v in self.looks.values():
            used[v] = used.get(v, 0) + 1
        best = None
        for i in range(n):
            c = self.names[(h + i) % n]
            if c == self.self_look and n > 1:
                continue
            if best is None or used.get(c, 0) < used.get(best, 0):
                best = c
        self.looks[k] = best
        return best

    def set_look(self, nick, name):
        name = name.lower()
        if name not in self.names:
            return None
        if nick.lower() in self.self_nicks:
            self.self_look = name
        else:
            self.looks[nick.lower()] = name
        for f in self.listeners:
            f(nick, name)
        return name

    def rename(self, old, new):
        o, n = old.lower(), new.lower()
        if o in self.looks:
            self.looks[n] = self.looks.pop(o)
        if o in self.self_nicks:
            self.self_nicks.discard(o)
            self.self_nicks.add(n)


APPEARS = re.compile(r"^#\s*appears\s+as\s+([A-Za-z0-9_\-]+)\.?\s*$", re.I)


def appears_as(text):
    """Comic Chat's '# Appears as <name>.' announcement -> name, or None."""
    m = APPEARS.match(text.strip())
    return m.group(1).lower() if m else None


# ---------------------------------------------------------------- text

MIRC = re.compile(r"\x03(\d{1,2}(,\d{1,2})?)?|\x04[0-9a-fA-F]{0,6}(,[0-9a-fA-F]{6})?|[\x02\x0f\x11\x16\x1d\x1e\x1f]")

EMOJI_MOOD = {
    "❤": "<3", "♥": "<3", "👍": "(y)",
    "☹": ":(", "🙁": ":(", "😢": ":(", "😭": ":(", "😞": ":(",
    "😂": ":D", "🤣": ":D", "😆": ":D", "😁": ":D", "😄": ":D",
    "😉": ";)", "😜": ";)", "😛": ";)",
    "😮": ":o", "😲": ":o", "😱": ":o",
    "😠": ">:(", "😡": ">:(", "🤬": ">:(",
    "😐": ":|", "😑": ":|", "🙄": ":|",
}


def strip_formatting(s):
    return MIRC.sub("", s)


def clean(s):
    s = strip_formatting(s)
    s = "".join(" " if c == "\t" else c for c in s if c == "\t" or unicodedata.category(c)[0] != "C" or c in "\u200d\ufe0f")
    return s.strip()


def mood_text(s):
    """The text as the rules see it: emoji become the matching emoticon."""
    out = []
    for c in s:
        if c in EMOJI_MOOD:
            out.append(" " + EMOJI_MOOD[c] + " ")
        elif 0x1F600 <= ord(c) <= 0x1F64F:
            out.append(" :) ")
        else:
            out.append(c)
    return "".join(out)


# ---------------------------------------------------------------- mood rules

FIND, FIND_I, WORD, WORD_I, START_I = range(5)
FACES = {"shout": "surprised", "laugh": "laugh", "happy": "happy", "sad": "sad", "coy": "wink",
         "angry": "angry", "scared": "surprised", "bored": "bored"}
GESTURE_OF = {"pointother": "point", "pointself": "self", "wave": "wave", "shrug": "shrug",
              "doublepoint": "armsup"}

RULES = [
    # --- Comic Chat's own (English) rules, in its order
    (WORD_I, "rotfl", 11, "laugh"), (WORD_I, "lol", 11, "laugh"), (FIND_I, "hehe", 11, "laugh"),
    (FIND, ":)", 10, "happy"), (FIND, ":-)", 10, "happy"),
    (FIND, ":(", 10, "sad"), (FIND, ":-(", 10, "sad"),
    (START_I, "you", 4, "pointother"), (WORD_I, "are you", 8, "pointother"), (WORD_I, "will you", 8, "pointother"),
    (WORD_I, "did you", 8, "pointother"), (WORD_I, "aren't you", 8, "pointother"),
    (WORD_I, "don't you", 8, "pointother"),
    (START_I, "i", 3, "pointself"), (WORD_I, "i'm", 7, "pointself"), (WORD_I, "i will", 7, "pointself"),
    (WORD_I, "i'll", 7, "pointself"), (WORD_I, "i am", 7, "pointself"),
    (START_I, "hi", 2, "wave"), (START_I, "bye", 3, "wave"), (START_I, "hello", 5, "wave"),
    (START_I, "welcome", 5, "wave"), (START_I, "howdy", 5, "wave"),
    (FIND, ";-)", 10, "coy"), (FIND, ";)", 10, "coy"),
    # --- the same rules in Dutch
    (FIND_I, "haha", 11, "laugh"), (FIND_I, "hihi", 11, "laugh"),
    (START_I, "jij", 4, "pointother"), (START_I, "jullie", 4, "pointother"),
    (WORD_I, "ben jij", 8, "pointother"), (WORD_I, "ben je", 8, "pointother"), (WORD_I, "heb jij", 8, "pointother"),
    (WORD_I, "heb je", 8, "pointother"), (WORD_I, "wil jij", 8, "pointother"), (WORD_I, "wil je", 8, "pointother"),
    (WORD_I, "kun jij", 8, "pointother"), (WORD_I, "kun je", 8, "pointother"), (WORD_I, "ga jij", 8, "pointother"),
    (WORD_I, "ga je", 8, "pointother"), (WORD_I, "weet jij", 8, "pointother"), (WORD_I, "weet je", 8, "pointother"),
    (START_I, "ik", 3, "pointself"), (WORD_I, "ik ben", 7, "pointself"), (WORD_I, "ik zal", 7, "pointself"),
    (WORD_I, "ik ga", 7, "pointself"), (WORD_I, "ik heb", 7, "pointself"),
    (START_I, "hoi", 3, "wave"), (START_I, "hallo", 5, "wave"), (START_I, "hey", 3, "wave"),
    (START_I, "doei", 4, "wave"), (START_I, "dag", 3, "wave"), (START_I, "welkom", 5, "wave"),
    (START_I, "goedemorgen", 5, "wave"), (START_I, "goedemiddag", 5, "wave"),
    (START_I, "goedenavond", 5, "wave"), (START_I, "moi", 3, "wave"),
]
EXTRA_RULES = [
    # not in Comic Chat (its ANGRY/SCARED/BORED rules are empty); weaker than all of the above
    (FIND_I, ":d", 2, "laugh"), (FIND_I, "xd", 2, "laugh"),
    (FIND, ":-p", 2, "coy"), (FIND, ":p", 2, "coy"), (FIND, ";p", 2, "coy"),
    (FIND, ":'(", 2, "sad"), (WORD_I, "jammer", 1, "sad"), (WORD_I, "helaas", 1, "sad"),
    (FIND, ">:(", 2, "angry"), (WORD_I, "grr", 2, "angry"), (WORD_I, "wtf", 2, "angry"), (WORD_I, "argh", 2, "angry"),
    (FIND_I, ":o", 2, "scared"), (WORD_I, "wow", 2, "scared"), (WORD_I, "omg", 2, "scared"),
    (FIND, ":|", 2, "bored"), (WORD_I, "meh", 2, "bored"), (WORD_I, "zzz", 2, "bored"), (WORD_I, "zucht", 2, "bored"),
    (FIND, "\\o/", 2, "doublepoint"), (WORD_I, "yay", 1, "doublepoint"), (WORD_I, "hoera", 1, "doublepoint"),
    (WORD_I, "idk", 1, "shrug"), (WORD_I, "geen idee", 1, "shrug"), (WORD_I, "misschien", 1, "shrug"),
]


def check_word(buff, sub):
    """textpose.cpp CheckWord: sub starting a word and ending at a space or punctuation."""
    i = buff.find(sub)
    while i >= 0:
        if i == 0 or buff[i - 1].isspace():
            after = buff[i + len(sub)] if i + len(sub) < len(buff) else ""
            if not after or after.isspace() or (not after.isalnum() and after != "_"):
                return True
        i = buff.find(sub, i + 1)
    return False


def all_caps(b):
    n = 0
    for c in b:
        if c.islower():
            return False
        if c.isupper():
            n += 1
    return n > 1


@dataclass
class Mood:
    emo: str = "neutral"
    gest: str = "none"
    kind: str = "say"
    target: str = ""
    gest_first: bool = False
    hl: bool = False


def analyze(text, speaker, is_member=lambda n: False, extra=True):
    m = Mood()
    buff = mood_text(text).lstrip()
    lower = buff.lower()
    best_face = best_gest = 0
    face, gest = "happy", "wave"

    def add(e, strength):
        nonlocal best_face, best_gest, face, gest
        if e in FACES:
            if strength > best_face:
                best_face, face = strength, e
        elif strength > best_gest:
            best_gest, gest = strength, e

    if all_caps(buff):
        add("shout", 9)
    if "!!!" in buff:
        add("shout", 9)
    for fn, arg, strength, em in RULES + (EXTRA_RULES if extra else []):
        if fn == FIND:
            hit = arg in buff
        elif fn == FIND_I:
            hit = arg in lower
        elif fn == WORD:
            hit = check_word(buff, arg)
        elif fn == WORD_I:
            hit = check_word(lower, arg)
        else:   # StartCompare2: only the start of the message, as Comic Chat effectively did
            hit = lower.startswith(arg) and not lower[len(arg):len(arg) + 1].isalnum()
        if hit:
            add(em, strength)
    if best_face:
        m.emo = FACES[face]
    m.gest_first = best_gest > best_face
    if best_gest:
        m.gest = GESTURE_OF[gest]
    # addressed to someone ("nick: ...")
    mt = re.match(r"^([^\s:,]{1,32})[:,]", text)
    if mt and mt.group(1).lower() != speaker.lower() and is_member(mt.group(1)):
        m.target = mt.group(1)
        if extra and not best_gest:
            m.gest = "point"
    letters = [c for c in text if c.isalpha()]
    upper = sum(1 for c in letters if c.isupper())
    if len(text) > 2 and text[0] == "(" and text[-1] == ")" and text.find(")") == len(text) - 1:
        m.kind = "think"
    elif (len(letters) >= 6 and upper * 100 >= len(letters) * 85) or "!!!" in text:
        m.kind = "shout"
    return m


def strip_cc_prefix(s):
    """Comic Chat clients prefix lines with '(#G..E..M.) '; returns (text, mode or None)."""
    if not s.startswith("(#"):
        return s, None
    end = s.find(") ")
    if end < 0:
        return s, None
    mode = None
    mi = s.find("M", 0, end)
    if 0 < mi < end and s[mi + 1:mi + 2].isdigit():
        mode = int(s[mi + 1])
    return s[end + 2:], mode


# ---------------------------------------------------------------- word wrap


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


def link_label(url):
    """How a link is lettered in a balloon: short, unbreakable, lower case."""
    u = urlparse(url)
    host = (u.hostname or url).removeprefix("www.")
    rest = (u.path or "").strip("/") or u.query
    label = host + ("/…" if rest else "")
    return label if len(label) <= 26 else label[:25] + "…"


class Wrapper:
    def __init__(self, style, lang="nl"):
        self.style = style
        self.keep = set()      # words never to break (link labels)
        self.h = hyph.get(lang)
        self.hard_broke = False
        self.hyphens = 0
        self.fill = False

    def width(self, t):
        return self.style.width(t)

    def hyphen_fit(self, w, room):
        """Longest head of w that fits in room, as (k, head): a break after a
        hyphen already in the word, or a hyphenation point (adds "-")."""
        if any(k in w for k in self.keep):
            return 0, ""
        cands = [(k, w[:k]) for k in range(2, len(w) - 1) if w[k - 1] == "-" and w[k - 2].isalpha()]
        for m in re.finditer(r"[^\W\d_]+", w):
            a, b = m.span()
            if b - a < 6 or b - a > 40:
                continue
            pts = self.h.points(w[a:b])
            cands += [(a + k, w[:a + k] + "-") for k in range(3, b - a - 2) if k in pts]
        for k, head in sorted(cands, reverse=True):
            if self.width(head) <= room:
                return k, head
        return 0, ""

    def wrap_at(self, s, max_w):
        lines, line = [], ""
        self.hard_broke = False
        self.hyphens = 0
        space = self.width(" ")
        for w in s.split():
            while True:
                line_w = self.width(line) + space if line else 0
                if line_w + self.width(w) <= max_w:
                    break
                room = max_w - line_w
                if self.width(w) > max_w or (self.fill and room >= max_w / 2):
                    k, head = self.hyphen_fit(w, room)
                    if k > 0:
                        self.hyphens += 1
                        line = (line + " " if line else "") + head
                        w = w[k:]
                        lines.append(line)
                        line = ""
                        continue
                if line:
                    lines.append(line)
                    line = ""
                    continue
                if self.width(w) <= max_w:
                    break
                k = len(w) - 1
                while k > 1 and self.width(w[:k]) > max_w:
                    k -= 1
                lines.append(w[:k])
                w = w[k:]
                self.hard_broke = True
            if w:
                line = (line + " " if line else "") + w
        if line or not lines:
            lines.append(line)
        return lines

    def widest(self, lines):
        return max((self.width(t) for t in lines), default=0)

    def wrap(self, s, max_w):
        """As many lines as needed at full width, evened out for a rounder balloon."""
        best = self.wrap_at(s, max_w)
        if len(best) < 2:
            return best
        want, hy = len(best), self.hyphens
        lo, hi = 20, int(max_w)
        while lo < hi:
            mid = (lo + hi) // 2
            n = len(self.wrap_at(s, mid))
            if n <= want and self.hyphens <= hy and not self.hard_broke:
                hi = mid
            else:
                lo = mid + 1
        return self.wrap_at(s, lo)


# ---------------------------------------------------------------- the comic of one channel


class Comic:
    MAX_PANELS = 600

    def __init__(self, cast, renderer, is_member=lambda n: False, extra_rules=True):
        self.cast = cast
        self.r = renderer          # for fonts and fits()
        self.is_member = is_member
        self.extra = extra_rules
        self.panels = []
        self.seq = 0
        self.first_seq = 1
        self.listeners = []        # f(panel, is_new)

    # --- panels
    def _changed(self, p, new):
        p.rev += 1
        for f in self.listeners:
            f(p, new)

    def current(self):
        return self.panels[-1] if self.panels else None

    def new_panel(self, when=0.0):
        prev = self.current()
        self.seq += 1
        p = Panel(self.seq, time=when)
        p.establishing = prev is None or prev.kind == "title"
        self.panels.append(p)
        if len(self.panels) > self.MAX_PANELS:
            del self.panels[0]
        return p

    def clear(self):
        self.panels.clear()

    def relook(self, nick, look):
        """Someone's look changed: redraw the newest panel with it."""
        p = self.current()
        if not p:
            return
        hit = False
        for a in p.actors:
            if a.nick.lower() == nick.lower():
                a.look = look
                hit = True
        if hit:
            self._changed(p, False)

    def rename(self, old, new):
        p = self.current()
        if p:
            for a in p.actors:
                if a.nick.lower() == old.lower():
                    a.nick = new

    # --- adding
    def _set_actor(self, p, i, nick):
        a = Actor(nick, self.cast.look_for(nick))
        if i < len(p.actors):
            p.actors[i] = a
        else:
            p.actors.append(a)
        return i

    def _find(self, p, nick):
        for i, a in enumerate(p.actors):
            if a.nick.lower() == nick.lower():
                return i
        return -1

    def _slot(self, p, nick):
        a = self._find(p, nick)
        if a >= 0:
            return a
        if len(p.actors) < G.MAX_ACTORS:
            return self._set_actor(p, len(p.actors), nick)
        listener = -1
        for i, ac in enumerate(p.actors):
            if not ac.spoke:
                listener = i
        return self._set_actor(p, listener, nick) if listener >= 0 else -1

    @staticmethod
    def _say(p, a, m, lines, w, links=()):
        ac = p.actors[a]
        ac.emo, ac.gest, ac.gest_first, ac.spoke = m.emo, m.gest, m.gest_first, True
        p.last_speaker = a
        p.balloons.append(Balloon(m.kind, a, lines, w, [lk for lk in links if any(lk[0] in t for t in lines)],
                                  m.hl))

    def _place(self, nick, m, chunk, w, when, links=()):
        p = self.current()
        if p and p.kind in ("title", "image"):
            p = None
        style = self.r.fonts.for_kind(m.kind)
        if p and len(p.balloons) < G.MAX_BALLOONS:
            a = self._find(p, nick)
            fresh = a >= 0 and p.actors[a].spoke and p.last_speaker != a
            if not fresh:
                flat = " ".join(chunk)
                wr = Wrapper(style, self._lang)
                wr.keep = {lk[0] for lk in links}
                for wi in range(9):
                    lines, tw = chunk, w
                    if wi:
                        width = (0, 110, 90, 72, 56)[1 + (wi - 1) % 4] * G.PW / 156
                        if width >= w:
                            continue
                        wr.fill = wi >= 5
                        lines = wr.wrap_at(flat, width)
                        wr.fill = False
                        if wr.hard_broke or wr.hyphens > 1 or len(lines) > G.MAX_LINES:
                            continue
                        tw = wr.widest(lines)
                    tmp = p.copy()
                    ta = self._slot(tmp, nick)
                    if ta < 0:
                        break
                    self._say(tmp, ta, m, lines, tw, links)
                    if self.r.fits(tmp):
                        i = self.panels.index(p)
                        tmp.rev = p.rev
                        self.panels[i] = tmp
                        self._changed(tmp, False)
                        return
        p = self.new_panel(when)
        p.actors = [Actor(nick, self.cast.look_for(nick))]
        self._say(p, 0, m, chunk, w, links)
        self._changed(p, True)

    def image(self, nick, url, when=0.0):
        """A shared picture: a panel of its own."""
        p = self.new_panel(when)
        p.kind = "image"
        p.establishing = False
        p.url, p.nick = url, nick
        self._changed(p, True)

    def say(self, nick, raw, action=False, when=0.0, hl=False):
        t, mode = strip_cc_prefix(clean(raw))
        if not t:
            return
        # links are lettered as short labels: kept out of the capitals and the rules
        found = find_urls(t)
        for i, (a, b, url) in reversed(list(enumerate(found))):
            t = t[:a] + f"\x00{i}\x00" + t[b:]
        m = analyze(re.sub(r"\x00\d+\x00", " ", t), nick, self.is_member, self.extra)
        m.hl = hl
        if mode == 2:
            m.kind = "whisper"
        elif mode == 3:
            m.kind = "think"
        elif mode == 4:
            m.kind = "shout"
        elif mode == 5:
            action = True
        if action:
            m.kind = "action"
            t = nick + " " + t
        elif m.kind == "think" and mode != 3:
            t = t[1:-1].strip()
        t = t.upper()                     # Comic Chat letters every balloon in capitals
        self._lang = hyph.guess_lang(re.sub(r"\x00\d+\x00", " ", t))
        links = []
        for i, (a, b, url) in enumerate(found):
            label = link_label(url)
            t = t.replace(f"\x00{i}\x00", label, 1)
            links.append((label, url))
        t = " ".join(t.split())
        if not t:
            return
        style = self.r.fonts.for_kind(m.kind)
        max_w = G.PW - 2 * G.BORDER - 12 if m.kind == "action" else G.TEXT_MAX_W
        wr = Wrapper(style, self._lang)
        wr.keep = {lk[0] for lk in links}
        lines = wr.wrap(t, max_w)
        for i in range(0, len(lines), G.MAX_LINES):
            chunk = lines[i:i + G.MAX_LINES]
            self._place(nick, m, chunk, wr.widest(chunk), when, links)

    def event(self, text, when=0.0):
        t = clean(text).upper()
        if not t:
            return
        style = self.r.fonts.balloon
        self._lang = hyph.guess_lang(t)
        wr = Wrapper(style, self._lang)
        max_w = G.PW - 2 * G.BORDER - 12
        lines = wr.wrap_at(t, max_w)
        if len(lines) > G.MAX_LINES:
            lines = lines[:G.MAX_LINES]
            last = lines[-1]
            while last and style.width(last + "…") > max_w:
                last = last[:-1]
            lines[-1] = last + "…"
        widest = wr.widest(lines)
        p = self.current()
        if p and p.kind in ("title", "image"):
            p = None
        if p and p.balloons:
            last = p.balloons[-1]
            if last.kind == "caption" and len(last.lines) + len(lines) <= G.MAX_LINES:
                tmp = p.copy()
                tl = tmp.balloons[-1]
                tl.lines += lines
                tl.w = max(tl.w, widest)
                if self.r.fits(tmp):
                    self.panels[-1] = tmp
                    self._changed(tmp, False)
                    return
        if p and len(p.balloons) < G.MAX_BALLOONS:
            tmp = p.copy()
            tmp.balloons.append(Balloon("caption", -1, lines, widest))
            if self.r.fits(tmp):
                self.panels[-1] = tmp
                self._changed(tmp, False)
                return
        p = self.new_panel(when)
        p.balloons.append(Balloon("caption", -1, lines, widest))
        self._changed(p, True)

    def title(self, channel, nicks, when=0.0):
        p = self.new_panel(when)
        p.kind = "title"
        p.establishing = False
        p.title = channel
        p.stars = [(n, self.cast.look_for(n)) for n in nicks[:G.MAX_STARS]]
        self._changed(p, True)
