"""IRC message parsing and formatting (RFC 1459/2812 with IRCv3 message tags)."""
import re
import time
from datetime import datetime, timezone

TAG_UNESCAPE = {":": ";", "s": " ", "\\": "\\", "r": "\r", "n": "\n"}


class Message:
    __slots__ = ("tags", "prefix", "command", "params")

    def __init__(self, command, params=(), prefix=None, tags=None):
        self.command = command.upper()
        self.params = list(params)
        self.prefix = prefix
        self.tags = tags or {}

    @property
    def nick(self):
        return self.prefix.split("!", 1)[0] if self.prefix else ""

    @property
    def userhost(self):
        return self.prefix.split("!", 1)[1] if self.prefix and "!" in self.prefix else ""

    def param(self, i, default=""):
        return self.params[i] if i < len(self.params) else default

    @property
    def time(self):
        """server-time tag as unix time, or now."""
        t = self.tags.get("time")
        if t:
            for fmt, n in (("%Y-%m-%dT%H:%M:%S.%f", 26), ("%Y-%m-%dT%H:%M:%S", 19)):
                try:
                    return datetime.strptime(t.rstrip("Z")[:n], fmt).replace(tzinfo=timezone.utc).timestamp()
                except ValueError:
                    pass
        return time.time()

    def __repr__(self):
        return f"<Message {self.prefix} {self.command} {self.params}>"


def unescape_tag(v):
    out, i = [], 0
    while i < len(v):
        c = v[i]
        if c == "\\" and i + 1 < len(v):
            out.append(TAG_UNESCAPE.get(v[i + 1], v[i + 1]))
            i += 2
        elif c == "\\":
            i += 1
        else:
            out.append(c)
            i += 1
    return "".join(out)


def parse(line):
    line = line.rstrip("\r\n")
    tags = {}
    if line.startswith("@"):
        raw, _, line = line[1:].partition(" ")
        for t in raw.split(";"):
            k, _, v = t.partition("=")
            tags[k] = unescape_tag(v)
        line = line.lstrip(" ")
    prefix = None
    if line.startswith(":"):
        prefix, _, line = line[1:].partition(" ")
        line = line.lstrip(" ")
    trailing = None
    if " :" in line:
        line, _, trailing = line.partition(" :")
    elif line.startswith(":"):
        trailing, line = line[1:], ""
    parts = line.split()
    if not parts:
        return None
    params = parts[1:]
    if trailing is not None:
        params.append(trailing)
    return Message(parts[0], params, prefix, tags)


def build(command, *params):
    params = [str(p) for p in params]
    for p in params[:-1]:
        if not p or " " in p or p.startswith(":"):
            raise ValueError(f"bad middle parameter {p!r}")
    if params and (not params[-1] or " " in params[-1] or params[-1].startswith(":")):
        params[-1] = ":" + params[-1]
    line = " ".join([command] + params)
    return line.replace("\r", " ").replace("\n", " ")


# ---------------------------------------------------------------- case mapping


def lower(s, casemapping="rfc1459"):
    s = s.lower()
    if casemapping == "rfc1459":
        return s.translate(str.maketrans("[]\\~", "{}|^"))
    if casemapping == "strict-rfc1459":
        return s.translate(str.maketrans("[]\\", "{}|"))
    return s


class ISupport:
    def __init__(self):
        self.prefix_modes = "ov"
        self.prefix_chars = "@+"
        self.chantypes = "#&"
        self.casemapping = "rfc1459"
        self.network = None
        self.chanmodes = ("beI", "k", "l", "imnpst")
        self.raw = {}

    def update(self, params):
        for p in params:
            if p.startswith("-"):
                self.raw.pop(p[1:], None)
                continue
            k, _, v = p.partition("=")
            self.raw[k] = v
            if k == "PREFIX":
                m = re.match(r"\((\w*)\)(.*)", v)
                if m and len(m.group(1)) == len(m.group(2)):
                    self.prefix_modes, self.prefix_chars = m.group(1), m.group(2)
            elif k == "CHANTYPES":
                self.chantypes = v or "#"
            elif k == "CASEMAPPING":
                self.casemapping = v.lower()
            elif k == "NETWORK":
                self.network = v
            elif k == "CHANMODES":
                parts = v.split(",")
                if len(parts) >= 4:
                    self.chanmodes = tuple(parts[:4])

    def is_channel(self, name):
        return bool(name) and name[0] in self.chantypes

    def split_prefix(self, nick):
        """'@+nick' -> ('@+', 'nick')"""
        i = 0
        while i < len(nick) and nick[i] in self.prefix_chars:
            i += 1
        return nick[:i], nick[i:]

    def mode_to_prefix(self, mode):
        i = self.prefix_modes.find(mode)
        return self.prefix_chars[i] if i >= 0 else ""

    def rank(self, prefixes):
        """lower is more important; 99 = no prefix"""
        return min((self.prefix_chars.find(c) for c in prefixes if c in self.prefix_chars), default=99)

    def lower(self, s):
        return lower(s, self.casemapping)


# ---------------------------------------------------------------- mIRC formatting

MIRC_COLOURS = [
    "#ffffff", "#000000", "#00007f", "#009300", "#ff0000", "#7f0000", "#9c009c", "#fc7f00",
    "#ffff00", "#00fc00", "#009393", "#00ffff", "#0000fc", "#ff00ff", "#7f7f7f", "#d2d2d2",
    "#470000", "#472100", "#474700", "#324700", "#004700", "#00472c", "#004747", "#002747",
    "#000047", "#2e0047", "#470047", "#47002a", "#740000", "#743a00", "#747400", "#517400",
    "#007400", "#007449", "#007474", "#004074", "#000074", "#4b0074", "#740074", "#740045",
    "#b50000", "#b56300", "#b5b500", "#7db500", "#00b500", "#00b571", "#00b5b5", "#0063b5",
    "#0000b5", "#7500b5", "#b500b5", "#b5006b", "#ff0000", "#ff8c00", "#ffff00", "#b2ff00",
    "#00ff00", "#00ffa0", "#00ffff", "#008cff", "#0000ff", "#a500ff", "#ff00ff", "#ff0098",
    "#ff5959", "#ffb459", "#ffff71", "#cfff60", "#6fff6f", "#65ffc9", "#6dffff", "#59b4ff",
    "#5959ff", "#c459ff", "#ff66ff", "#ff59bc", "#ff9c9c", "#ffd39c", "#ffff9c", "#e2ff9c",
    "#9cff9c", "#9cffdb", "#9cffff", "#9cd3ff", "#9c9cff", "#dc9cff", "#ff9cff", "#ff94d3",
    "#000000", "#131313", "#282828", "#363636", "#4d4d4d", "#656565", "#818181", "#9f9f9f",
    "#bcbcbc", "#e2e2e2", "#ffffff",
]

_FMT = re.compile(r"\x03(\d{1,2})?(?:,(\d{1,2}))?|\x04([0-9a-fA-F]{6})?(?:,([0-9a-fA-F]{6}))?|[\x02\x0f\x11\x16\x1d\x1e\x1f]")


def format_spans(text):
    """Split mIRC-formatted text into (text, style) spans.
    style: dict with bold, italic, underline, strike, mono, fg, bg (hex or None)."""
    st = {"bold": False, "italic": False, "underline": False, "strike": False, "mono": False,
          "fg": None, "bg": None, "reverse": False}
    out = []
    pos = 0
    for m in _FMT.finditer(text):
        if m.start() > pos:
            out.append((text[pos:m.start()], dict(st)))
        pos = m.end()
        c = m.group(0)[0]
        if c == "\x02":
            st["bold"] = not st["bold"]
        elif c == "\x1d":
            st["italic"] = not st["italic"]
        elif c == "\x1f":
            st["underline"] = not st["underline"]
        elif c == "\x1e":
            st["strike"] = not st["strike"]
        elif c == "\x11":
            st["mono"] = not st["mono"]
        elif c == "\x16":
            st["reverse"] = not st["reverse"]
        elif c == "\x0f":
            for k in st:
                st[k] = False if isinstance(st[k], bool) else None
        elif c == "\x03":
            fg, bg = m.group(1), m.group(2)
            if fg is None:
                st["fg"] = st["bg"] = None
            else:
                n = int(fg)
                st["fg"] = MIRC_COLOURS[n] if n < len(MIRC_COLOURS) else None
                if bg is not None:
                    n = int(bg)
                    st["bg"] = MIRC_COLOURS[n] if n < len(MIRC_COLOURS) else None
        elif c == "\x04":
            fg, bg = m.group(3), m.group(4)
            if fg is None:
                st["fg"] = st["bg"] = None
            else:
                st["fg"] = "#" + fg
                if bg:
                    st["bg"] = "#" + bg
    if pos < len(text):
        out.append((text[pos:], dict(st)))
    return out


def strip(text):
    return _FMT.sub("", text)


def split_utf8(text, limit):
    """Split text in pieces of at most `limit` UTF-8 bytes, at spaces where possible."""
    out = []
    while len(text.encode()) > limit:
        cut = limit
        b = text.encode()[:cut]
        s = b.decode("utf-8", "ignore")
        sp = s.rfind(" ")
        if sp > len(s) // 2:
            s = s[:sp]
        out.append(s)
        text = text[len(s):].lstrip(" ")
    if text or not out:
        out.append(text)
    return out
