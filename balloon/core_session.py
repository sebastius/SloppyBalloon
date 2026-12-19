"""The core's model (core/src/model.rs) mirrored into balloon.model's objects, which the GTK
UI listens to. The core tells what changed on its own threads; the changes are applied on the
GLib main loop, in order. Lines come from the core as what happened (a join, a kick with its
victim and reason); here they get their words, in the user's language.

A backend that makes its networks in Python (IRC: irc/client.py) hands them over with
track_network(); for networks the core makes by itself (The Lounge's), the backends' factories
make the model.Network (and say which model.Session it goes in).
"""
from gi.repository import GLib

from . import model
from .i18n import _
from .irc.protocol import ISupport, _core
from .model import Buffer, Line

_session = None
_mirror = None


class _Listener(_core.ModelListener):
    def on_model(self, event):
        GLib.idle_add(_mirror.apply, event)


def session():
    """The core's Session of this app (one for all networks)."""
    global _session, _mirror
    if _session is None:
        _mirror = Mirror()
        _session = _core.Session(_Listener())
    return _session


def mirror():
    session()
    return _mirror


KINDS = {"PRIVMSG": model.PRIVMSG, "ACTION": model.ACTION, "NOTICE": model.NOTICE, "JOIN": model.JOIN,
         "PART": model.PART, "QUIT": model.QUIT, "KICK": model.KICK, "NICK": model.NICK, "TOPIC": model.TOPIC,
         "MODE": model.MODE, "INFO": model.INFO, "ERROR": model.ERROR, "MOTD": model.MOTD, "WHOIS": model.WHOIS,
         "CTCP": model.CTCP, "INVITE": model.INVITE, "AWAY": model.AWAY}
BUFFER_KINDS = {"SERVER": Buffer.SERVER, "CHANNEL": Buffer.CHANNEL, "QUERY": Buffer.QUERY}

WHOIS_LABELS = {311: "{0} ({1}@{2}): {4}", 312: "{0} on {1} ({2})", 318: "{0}: end of WHOIS", 319: "{0} in {1}",
                330: "{0} is logged in as {1}", 301: "{0} is away: {1}", 314: "{0} was {1}@{2}: {4}",
                369: "{0}: end of WHOWAS"}


def _arg(a, i):
    return a[i] if len(a) > i else ""


def _why(text, reason):
    return text + (f" ({reason})" if reason else "")


def words(cl, buf):
    """The text of a core line (in buf), in the user's language; None: not shown."""
    k, code, a, n = cl.kind.name, cl.code, list(cl.args), cl.nick
    if k in ("PRIVMSG", "ACTION", "NOTICE", "MOTD") or (k in ("INFO", "ERROR") and not code):
        return cl.text
    if k == "JOIN":
        return _("You joined {c}").format(c=_arg(a, 0)) if cl.own else _("{n} joined").format(n=n)
    if k == "PART":
        if cl.own:
            return _("You left {c}").format(c=buf.name)
        return _why(_("{n} left").format(n=n), _arg(a, 0))
    if k == "QUIT":
        return _why(_("{n} quit").format(n=n), _arg(a, 0))
    if k == "KICK":
        if cl.own:
            return _("{k} kicked you ({why})").format(k=n, why=_arg(a, 1))
        return _("{k} kicked {n} ({why})").format(k=n, n=_arg(a, 0), why=_arg(a, 1))
    if k == "NICK":
        new = _arg(a, 0)
        if cl.own:
            return _("You are now known as {n}").format(n=new)
        return _("{o} is now known as {n}").format(o=n, n=new)
    if k == "TOPIC":
        if code == "is":
            return _("Topic: {t}").format(t=_arg(a, 0))
        return _("{n} changed the topic to: {t}").format(n=n, t=_arg(a, 0))
    if k == "MODE":
        if code == "channel":
            return _("Channel modes: {m}").format(m=_arg(a, 0))
        if code == "user":
            return _("Mode {m}").format(m=_arg(a, 0))
        return _("{n} sets mode {m}").format(n=n, m=_arg(a, 0))
    if k == "INVITE":
        return _("{n} invites you to {c}").format(n=n, c=_arg(a, 0))
    if k == "CTCP":
        if code == "reply":
            return _("CTCP reply from {n}: {t}").format(n=n, t=_arg(a, 0))
        return _("CTCP {c} from {n}").format(c=_arg(a, 0), n=n)
    if k == "WHOIS":
        num = int(code) if code.isdigit() else 0
        if num == 317 and len(a) > 1 and a[1].isdigit():
            s = int(a[1])
            return _("{nick} is idle for {t}").format(nick=a[0], t=f"{s // 3600}h{s % 3600 // 60:02d}m{s % 60:02d}s")
        fmt = WHOIS_LABELS.get(num)
        try:
            return fmt.format(*a) if fmt else " ".join(a)
        except IndexError:
            return " ".join(a)
    # the connection's own lines
    if code == "connecting":
        return _("Connecting to {host}:{port}{tls}…").format(host=_arg(a, 0), port=_arg(a, 1),
                                                             tls=" (TLS)" if _arg(a, 2) else "")
    if code == "connect-failed":
        return _("Cannot connect: {err}").format(err=_arg(a, 0))
    if code == "lost":
        why = {"closed": _("closed by the server"), "no-answer": _("no answer from the server")}.get(
            _arg(a, 0), _arg(a, 1))
        return _("Connection lost: {why}").format(why=why)
    if code == "reconnecting":
        return _("Reconnecting in {n} seconds…").format(n=_arg(a, 0))
    if code == "closed":
        return None
    if code == "nick-taken":
        return _("Nickname {n} is taken, trying {m}").format(n=_arg(a, 0), m=_arg(a, 1))
    if code == "sasl-ok":
        return _("Logged in with SASL")
    if code == "sasl-failed":
        return _("SASL login failed") if _arg(a, 0) == "904" else None
    if code == "sasl-no-plain":
        return _("The server offers no SASL PLAIN")
    if code == "no-talk-here":
        return _("You can't talk in the server window; use /msg or /quote")
    if code == "not-connected":
        return _("Not connected")
    if code == "no-one-for-mode":
        return _("Nobody to give or take that mode")
    if code == "sent":
        return f"→ {_arg(a, 0)}: {_arg(a, 1)}"
    if code == "help":
        return _("Commands: /join /part /msg /query /me /nick /topic /whois /mode /op /voice /kick /ban "
                 "/invite /away /back /notice /ctcp /ping /names /list /quote /close /clear "
                 "/appear <character> /connect /quit")
    return cl.text or " ".join(a)


def status_text(st):
    S = _core.NetStatus
    if isinstance(st, S.CONNECTING):
        return False, _("Connecting to {host}…").format(host=st.host)
    if isinstance(st, S.LOGGING_IN):
        return False, _("Logging in…")
    if isinstance(st, S.CONNECTED):
        return True, _("Connected")
    if isinstance(st, S.WAITING_TO_RECONNECT):
        return False, _("Waiting to reconnect")
    if isinstance(st, S.OFFLINE):
        return False, _("Network offline")
    return False, _("Disconnected")


def member(m):
    return model.Member(m.nick, m.prefix, away=m.away, account=m.account, host=m.host)


class Mirror:
    def __init__(self):
        self.nets = {}      # core network id -> model.Network
        self.bufs = {}      # core buffer id -> model.Buffer
        self.made = {}      # core network id -> the model.Session a factory's network went in
        self.factories = []  # fn(NetworkInfo) -> model.Network or None, for networks the core made

    def track_network(self, core_id, net):
        """net (a model.Network, already in the app's session) mirrors the core's network core_id."""
        self.nets[core_id] = net
        net.core_id = core_id
        net.isupport = ISupport(session().isupport(core_id))

    def untrack_network(self, core_id):
        net = self.nets.pop(core_id, None)
        if net:
            for k, b in list(self.bufs.items()):
                if b.network is net:
                    del self.bufs[k]

    def buffer(self, core_id):
        return self.bufs.get(core_id)

    def ensure(self, info):
        """The mirror's buffer for a core BufferInfo, made now if the event has not come yet."""
        b = self.bufs.get(info.id)
        if b is None:
            net = self.nets.get(info.network)
            if net is None:
                return None
            kind = BUFFER_KINDS[info.kind.name]
            b = net.server if kind == Buffer.SERVER else net.add_buffer(info.name, kind)
            b.core_id = info.id
            b.joined = info.joined
            if getattr(net.backend, "is_lounge", False):
                b.lounge_id = info.id        # a buffer of The Lounge's (closed with its /close)
                b.muted = info.muted
                b.unread, b.highlights = info.unread, info.highlights
            self.bufs[info.id] = b
        return b

    def apply(self, e):
        try:
            self._apply(e)
        except Exception:
            import traceback
            traceback.print_exc()
        return False

    def _apply(self, e):
        E = _core.ModelEvent
        if isinstance(e, E.LINE_ADDED):
            b = self.bufs.get(e.buffer)
            if b is None:
                return
            cl = e.line
            text = words(cl, b)
            if text is None:
                return
            extra = {"tags": dict(cl.tags)}
            if cl.kind.name == "JOIN" and cl.args:
                extra["host"] = cl.args[0] or None
            if cl.kind.name == "NICK" and cl.args:
                extra["new"] = cl.args[0]
            nick = cl.nick
            if cl.kind.name == "NOTICE" and cl.own:
                text = f"→ {cl.text}"
            line = Line(KINDS[cl.kind.name], nick, text, cl.own, when=cl.time, highlight=cl.highlight,
                        history=cl.history, extra=extra)
            b.add(line)
        elif isinstance(e, (E.MEMBER_CHANGED, E.MEMBER_REMOVED, E.MEMBER_RENAMED, E.MEMBERS_RESET)):
            b = self.bufs.get(e.buffer)
            if b is None:
                return
            if isinstance(e, E.MEMBERS_RESET):
                b.members.clear()
                for m in e.members:
                    b.members[b.network.lower(m.nick)] = member(m)
            elif isinstance(e, E.MEMBER_CHANGED):
                b.members[b.network.lower(e.member.nick)] = member(e.member)
            elif isinstance(e, E.MEMBER_REMOVED):
                b.remove_member(e.nick)
            else:
                b.rename_member(e.old, e.new)
            b.emit("members")
        elif isinstance(e, E.BUFFER_ADDED):
            self.ensure(e.buffer)
        elif isinstance(e, E.BUFFER_CHANGED):
            info = e.buffer
            b = self.ensure(info)
            if b is None:
                return
            if b.kind != Buffer.SERVER and info.name != b.name:
                b.network.rename_buffer(b, info.name)
            if b.topic != info.topic:
                b.topic = info.topic
                b.topic_by = info.topic_by
                b.emit("topic")
            b.topic_by = info.topic_by or b.topic_by
            state = False
            if b.joined != info.joined:
                b.joined = info.joined
                state = True
            if info.muted is not None and info.muted != b.muted:
                b.muted = info.muted
                if b.muted:
                    b.unread = 0
                state = True
            if state:
                b.emit("state")
        elif isinstance(e, E.BUFFER_REMOVED):
            b = self.bufs.pop(e.buffer, None)
            if b is not None and b.network.buffer(b.name) is b:
                b.network.remove_buffer(b)
        elif isinstance(e, E.CLEARED):
            b = self.bufs.get(e.buffer)
            if b is not None and b.lines:
                b.clear()
        elif isinstance(e, (E.NETWORK_ADDED, E.NETWORK_CHANGED)):
            info = e.network
            net = self.nets.get(info.id)
            if net is None:
                for make in list(self.factories):
                    made = make(info)
                    if made is not None:
                        net, where = made
                        self.track_network(info.id, net)
                        net.server.core_id = info.server
                        net.server.lounge_id = info.server
                        self.bufs[info.server] = net.server
                        self.made[info.id] = where
                        where.add(net)
                        break
            if net is None:
                return
            if info.name != net.name:
                net.name = net.server.name = info.name
                net.server.emit("state")
            if info.nick != net.nick:
                net.nick = info.nick
                net.emit("nick")
            connected, text = status_text(info.status)
            if (connected, text) != (net.connected, net.status):
                net.set_status(connected, text)
        elif isinstance(e, E.NETWORK_REMOVED):
            net = self.nets.get(e.network)
            self.untrack_network(e.network)
            where = self.made.pop(e.network, None)
            if where is not None and net is not None:
                where.remove(net)
        elif isinstance(e, E.NICK_CHANGED):
            net = self.nets.get(e.network)
            app = getattr(net and net.backend, "app", None)
            if app:
                app.cast.rename(e.old, e.new)
        elif isinstance(e, E.USER_HOST):
            net = self.nets.get(e.network)
            if net:
                net.set_host(e.nick, e.host)
        elif isinstance(e, E.WHOIS):
            net = self.nets.get(e.network)
            app = getattr(net and net.backend, "app", None)
            if app:
                i = e.info
                d = {k: getattr(i, k) for k in ("nick", "ident", "hostname", "real_name", "server", "server_info",
                                                 "operator", "idle", "logon", "channels", "account", "away",
                                                 "actual_host") if getattr(i, k) is not None}
                for k in ("error", "whowas", "secure"):
                    if getattr(i, k):
                        d[k] = True
                app.on_whois(net, d)
        elif isinstance(e, E.BANS):
            b = self.bufs.get(e.buffer)
            if b is not None:
                b.bans = [(x.mask, x.set_by, x.time) for x in e.bans]
                b.emit("bans")
        elif isinstance(e, E.WELCOME):
            net = self.nets.get(e.network)
            if net and hasattr(net.backend, "on_welcome"):
                net.backend.on_welcome()
        elif isinstance(e, (E.HISTORY_BEGIN, E.HISTORY_END)):
            b = self.bufs.get(e.buffer)
            app = getattr(b and b.network.backend, "app", None)
            if b is not None:
                if isinstance(e, E.HISTORY_END):
                    b.history_done = True
                if app:
                    (app.history_begin if isinstance(e, E.HISTORY_BEGIN) else app.history_end)(b)
        elif isinstance(e, E.WANT_OPEN):
            b = self.bufs.get(e.buffer)
            app = getattr(b and b.network.backend, "app", None)
            if app:
                app.want_open(b.network, b.name)
        elif isinstance(e, E.JOINED):
            b = self.bufs.get(e.buffer)
            app = getattr(b and b.network.backend, "app", None)
            if app:
                app.on_joined(b)

