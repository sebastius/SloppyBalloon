"""Networks, buffers (server window, channels, queries) and their messages.

Backends fill these in: IRC networks through the core's model (mirrored by
core_session.Mirror), The Lounge directly (lounge.LoungeAccount). The UI listens. Listeners are plain callables: obj.connect("signal", fn)."""
import fnmatch
import itertools
import time


class Signals:
    def __init__(self):
        self._handlers = {}
        self._ids = itertools.count(1)

    def connect(self, name, fn):
        hid = next(self._ids)
        self._handlers.setdefault(name, {})[hid] = fn
        return hid

    def disconnect(self, hid):
        for h in self._handlers.values():
            h.pop(hid, None)

    def emit(self, name, *args):
        for fn in list(self._handlers.get(name, {}).values()):
            fn(self, *args)


# message kinds
PRIVMSG, ACTION, NOTICE = "privmsg", "action", "notice"
JOIN, PART, QUIT, KICK, NICK, TOPIC, MODE = "join", "part", "quit", "kick", "nick", "topic", "mode"
INFO, ERROR, MOTD, WHOIS, CTCP, INVITE, AWAY = "info", "error", "motd", "whois", "ctcp", "invite", "away"
EVENTS = {JOIN, PART, QUIT, KICK, NICK, TOPIC, MODE, INVITE, AWAY}


class Line:
    __slots__ = ("time", "kind", "nick", "text", "self", "highlight", "id", "history", "extra")

    def __init__(self, kind, nick, text, self_=False, when=None, highlight=False, history=False, extra=None):
        self.kind, self.nick, self.text = kind, nick or "", text or ""
        self.self = self_
        self.time = when or time.time()
        self.highlight = highlight
        self.history = history
        self.id = None
        self.extra = extra or {}


class Member:
    __slots__ = ("nick", "prefix", "away", "account", "host")

    def __init__(self, nick, prefix="", away=False, account=None, host=None):
        self.nick, self.prefix, self.away, self.account, self.host = nick, prefix, away, account, host


class Buffer(Signals):
    """signals: line(Line), members, topic, state, cleared, bans"""
    SERVER, CHANNEL, QUERY = "server", "channel", "query"
    MAX_LINES = 20000

    def __init__(self, network, name, kind):
        super().__init__()
        self.network = network
        self.name = name
        self.kind = kind
        self.topic = ""
        self.topic_by = ""
        self.members = {}          # lowercase nick -> Member
        self.lines = []
        self.unread = 0
        self.highlights = 0
        self.joined = kind != Buffer.CHANNEL
        self.lounge_id = None       # The Lounge channel id
        self.bans = None            # [(mask, set by, unix time or None)] once asked for
        self.muted = None           # True/False as The Lounge says; None: the app's own setting
        self.comic = None           # made by the UI
        self.history_done = False

    @property
    def key(self):
        return self.network.lower(self.name)

    @property
    def label(self):
        return self.network.name if self.kind == Buffer.SERVER else self.name

    def add(self, line):
        self.lines.append(line)
        if len(self.lines) > self.MAX_LINES:
            del self.lines[: len(self.lines) - self.MAX_LINES]
        self.emit("line", line)

    def clear(self):
        self.lines.clear()
        self.emit("cleared")

    # members
    def member(self, nick):
        return self.members.get(self.network.lower(nick))

    def add_member(self, nick, prefix="", **kw):
        m = self.members.get(self.network.lower(nick))
        if m:
            m.nick = nick
            if prefix:
                m.prefix = prefix
            if kw.get("host"):
                m.host = kw["host"]
        else:
            m = self.members[self.network.lower(nick)] = Member(nick, prefix, **kw)
        return m

    def remove_member(self, nick):
        return self.members.pop(self.network.lower(nick), None)

    def rename_member(self, old, new):
        m = self.members.pop(self.network.lower(old), None)
        if m:
            m.nick = new
            self.members[self.network.lower(new)] = m
        return m

    def is_member(self, nick):
        return self.network.lower(nick) in self.members

    def sorted_members(self):
        isup = self.network.isupport
        return sorted(self.members.values(), key=lambda m: (isup.rank(m.prefix) if isup else 99, m.nick.lower()))

    def expand_nicks(self, args, mode, add):
        """The nicks for /op, /voice and friends: a word with * or ? matches the people
        in the channel (yourself left out) who do not have mode yet (add) or do (not add)."""
        net, isup = self.network, self.network.isupport
        modes, chars = (isup.prefix_modes, isup.prefix_chars) if isup else ("ov", "@+")
        pc = chars[modes.index(mode)] if mode in modes else ""
        out = []
        for a in args:
            if "*" not in a and "?" not in a:
                out.append(a)
                continue
            pat = net.lower(a)
            out += [m.nick for m in self.sorted_members()
                    if not net.is_self(m.nick) and fnmatch.fnmatchcase(net.lower(m.nick), pat)
                    and (pc in m.prefix) != add]
        seen = set()
        return [n for n in out if not (net.lower(n) in seen or seen.add(net.lower(n)))]

    def mark_read(self):
        if self.unread or self.highlights:
            self.unread = self.highlights = 0
            self.emit("state")


class Network(Signals):
    """signals: buffer-added(Buffer), buffer-removed(Buffer), state, nick, userhost(nick, host)"""

    def __init__(self, name, backend=None):
        super().__init__()
        self.name = name
        self.backend = backend
        self.nick = ""
        self.connected = False
        self.status = ""            # human readable
        self.isupport = None
        self.buffers = {}
        self.server = self.add_buffer(name, Buffer.SERVER)
        self.uuid = None
        self.config_id = None

    def lower(self, s):
        return self.isupport.lower(s) if self.isupport else s.lower()

    def is_channel(self, name):
        return self.isupport.is_channel(name) if self.isupport else name[:1] in "#&"

    def add_buffer(self, name, kind):
        k = self.lower(name) if kind != Buffer.SERVER else "\x00server"
        b = self.buffers.get(k)
        if b:
            return b
        b = Buffer(self, name, kind)
        self.buffers[k] = b
        self.emit("buffer-added", b)
        return b

    def buffer(self, name):
        return self.buffers.get(self.lower(name))

    def remove_buffer(self, b):
        for k, v in list(self.buffers.items()):
            if v is b:
                del self.buffers[k]
                self.emit("buffer-removed", b)

    def rename_buffer(self, b, new):
        for k, v in list(self.buffers.items()):
            if v is b:
                del self.buffers[k]
        b.name = new
        self.buffers[self.lower(new)] = b
        b.emit("state")

    def ordered(self):
        bs = [self.server]
        rest = [b for b in self.buffers.values() if b is not self.server]
        rest.sort(key=lambda b: (b.kind != Buffer.CHANNEL, b.name.lower()))
        return bs + rest

    def set_status(self, connected, status):
        self.connected = connected
        self.status = status
        self.emit("state")

    def set_host(self, nick, host):
        """nick's user@host, as found out: into every channel they are in."""
        if not host or "@" not in host:
            return
        for b in self.buffers.values():
            m = b.members.get(self.lower(nick))
            if m:
                m.host = host
        self.emit("userhost", nick, host)

    def is_self(self, nick):
        return bool(nick) and self.lower(nick) == self.lower(self.nick)


class Session(Signals):
    """All networks. signals: network-added, network-removed"""

    def __init__(self):
        super().__init__()
        self.networks = []

    def add(self, net):
        self.networks.append(net)
        self.emit("network-added", net)

    def remove(self, net):
        if net in self.networks:
            self.networks.remove(net)
            self.emit("network-removed", net)
