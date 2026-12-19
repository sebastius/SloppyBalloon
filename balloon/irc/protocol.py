"""IRC messages, case mapping, ISUPPORT and mIRC formatting.

The work is done by the shared core (core/src/proto.rs and format.rs, in Rust); this module
keeps the shape the rest of the app was written against."""
import time

try:
    from .._core import balloon_core as _core
except ImportError as e:   # a source checkout without a built core
    raise ImportError("The core of Sloppy Balloon is not built: run tools/build-core.sh "
                      "(it needs Rust, see https://rustup.rs)") from e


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
        got = _core.server_time(t) if t else None
        return got if got is not None else time.time()

    def __repr__(self):
        return f"<Message {self.prefix} {self.command} {self.params}>"


def parse(line):
    m = _core.parse(line)
    if m is None:
        return None
    msg = Message.__new__(Message)
    msg.command, msg.params, msg.prefix, msg.tags = m.command, m.params, m.prefix, m.tags
    return msg


def build(command, *params):
    try:
        return _core.build(command, [str(p) for p in params])
    except _core.ProtoError as e:
        raise ValueError(str(e)) from None


def lower(s, casemapping="rfc1459"):
    return _core.lower(s, casemapping)


class _Raw:
    """ISUPPORT tokens as the server sent them: .get("MODES")."""
    __slots__ = ("_s",)

    def __init__(self, s):
        self._s = s

    def get(self, key, default=None):
        v = self._s.raw(key)
        return default if v is None else v


class ISupport:
    """What the server supports (numeric 005); the state lives in the core."""

    def __init__(self, core=None):
        """core: the core's ISupport of a network, to share; none: a new one."""
        self._s = core if core is not None else _core.ISupport()
        self.raw = _Raw(self._s)

    def update(self, params):
        self._s.update(list(params))

    prefix_modes = property(lambda self: self._s.prefix_modes())
    prefix_chars = property(lambda self: self._s.prefix_chars())
    casemapping = property(lambda self: self._s.casemapping())
    network = property(lambda self: self._s.network())
    chanmodes = property(lambda self: tuple(self._s.chanmodes()))
    chantypes = property(lambda self: self._s.chantypes(), lambda self, v: self._s.set_chantypes(v))

    def set_prefix(self, modes, chars):
        self._s.set_prefix(modes, chars)

    def is_channel(self, name):
        return self._s.is_channel(name)

    def split_prefix(self, nick):
        """'@+nick' -> ('@+', 'nick')"""
        p = self._s.split_prefix(nick)
        return p.prefix, p.nick

    def mode_to_prefix(self, mode):
        return self._s.mode_to_prefix(mode)

    def rank(self, prefixes):
        """lower is more important; 99 = no prefix"""
        return self._s.rank(prefixes)

    def lower(self, s):
        return self._s.lower(s)


_STYLE = ("bold", "italic", "underline", "strike", "mono", "reverse", "fg", "bg")


def format_spans(text):
    """Split mIRC-formatted text into (text, style) spans.
    style: dict with bold, italic, underline, strike, mono, reverse, fg, bg (hex or None)."""
    return [(s.text, {k: getattr(s.style, k) for k in _STYLE}) for s in _core.format_spans(text)]


def strip(text):
    return _core.strip(text)


def split_utf8(text, limit):
    """Split text in pieces of at most `limit` UTF-8 bytes, at spaces where possible."""
    return _core.split_utf8(text, max(1, int(limit)))
