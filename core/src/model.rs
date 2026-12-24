//! What the app shows: networks, their buffers (the server window, channels and queries), the
//! lines in them and the people in channels. The backends (IRC, The Lounge) change it; the app
//! is told every change through a [`ModelListener`], and can ask for the state at any time.
//!
//! Lines carry what happened, not finished sentences: a join is kind Join with the nick, a
//! kick has the victim and the reason in its args. Each app words them in its own language.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use crate::proto::ISupport;

pub const MAX_LINES: usize = 20000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum BufferKind {
    Server,
    Channel,
    Query,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum LineKind {
    Privmsg,
    Action,
    Notice,
    Join,
    Part,
    Quit,
    Kick,
    Nick,
    Topic,
    Mode,
    Info,
    Error,
    Motd,
    Whois,
    Ctcp,
    Invite,
    Away,
}

/// One line in a buffer.
///
/// For talk (Privmsg, Action, Notice) `text` is what was said. For events, `args` says what
/// happened, and `code` tells the special cases apart:
///
/// | kind  | code             | args                         |
/// |-------|------------------|------------------------------|
/// | Join  |                  | [user@host]                  |
/// | Part  |                  | [reason]                     |
/// | Quit  |                  | [reason]                     |
/// | Kick  |                  | [victim, reason]             |
/// | Nick  |                  | [new nick]                   |
/// | Topic | "set"            | [topic] (nick set it)        |
/// | Topic | "is"             | [topic] (on joining)         |
/// | Mode  |                  | [modes and their arguments]  |
/// | Mode  | "channel"        | [the channel's modes]        |
/// | Mode  | "user"           | [our own user modes]         |
/// | Ctcp  | "request"        | [command] (nick asked us)    |
/// | Ctcp  | "reply"          | [the reply]                  |
/// | Invite|                  | [channel]                    |
/// | Whois | numeric          | the numeric's params, after our nick |
/// | Info  | "connecting"     | [host, port, "tls" or ""]    |
/// | Error | "connect-failed" | [message]                    |
/// | Error | "lost"           | ["closed", "no-answer" or "error", message] |
/// | Info  | "reconnecting"   | [seconds]                    |
/// | Info  | "closed"         | []                           |
/// | Info  | "nick-taken"     | [taken, trying]              |
/// | Info  | "sasl-ok"        | []                           |
/// | Error | "sasl-failed"    | [numeric]                    |
/// | Error | "sasl-no-plain"  | []                           |
/// | Error | "no-talk-here"   | [] (talking in the server window) |
/// | Error | "not-connected"  | []                           |
///
/// Other Info, Error and Motd lines have their text in `text`, as the server sent it.
///
/// Talk that could not be read (Matrix: not decrypted) has code "undecryptable" and no text.
///
/// Lines from backends that know them (Matrix, IRCv3) can change after they were added
/// (edited, deleted, reactions): the app hears LineChanged with the whole line again.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Line {
    pub id: u64,
    /// Unix time, in seconds.
    pub time: f64,
    pub kind: LineKind,
    pub nick: String,
    pub text: String,
    /// We said or did it.
    pub own: bool,
    pub highlight: bool,
    /// From the backlog (The Lounge's history), not new.
    pub history: bool,
    pub code: String,
    pub args: Vec<String>,
    /// The IRCv3 tags of the message (account, msgid, ...). Matrix: account is the
    /// sender's user id.
    pub tags: HashMap<String, String>,
    /// The backend's id of the message (Matrix: the event id), "" when it has none.
    pub msgid: String,
    /// The sender changed the text afterwards.
    pub edited: bool,
    /// The message was deleted: its text is gone.
    pub deleted: bool,
    /// The message this one answers.
    pub reply: Option<Quote>,
    pub reactions: Vec<Reaction>,
    /// Answers in this message's thread (Matrix threads).
    pub thread_replies: u32,
}

/// The message a line answers, shortened.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Quote {
    pub msgid: String,
    pub nick: String,
    /// The sender's account (Matrix: user id), "" when not known.
    pub account: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Reaction {
    /// The emoji (or text) reacted with.
    pub key: String,
    pub count: u32,
    /// We are one of them.
    pub own: bool,
    /// Who reacted, by name.
    pub nicks: Vec<String>,
}

impl Line {
    pub fn new(kind: LineKind, nick: &str, text: &str) -> Line {
        Line {
            id: 0,
            time: now(),
            kind,
            nick: nick.to_string(),
            text: text.to_string(),
            own: false,
            highlight: false,
            history: false,
            code: String::new(),
            args: Vec::new(),
            tags: HashMap::new(),
            msgid: String::new(),
            edited: false,
            deleted: false,
            reply: None,
            reactions: Vec::new(),
            thread_replies: 0,
        }
    }
    pub fn event(kind: LineKind, nick: &str, args: Vec<String>) -> Line {
        Line {
            args,
            ..Line::new(kind, nick, "")
        }
    }
    pub fn coded(kind: LineKind, code: &str, args: Vec<String>) -> Line {
        Line {
            code: code.to_string(),
            args,
            ..Line::new(kind, "", "")
        }
    }
    pub fn at(mut self, time: Option<f64>) -> Line {
        if let Some(t) = time {
            self.time = t;
        }
        self
    }
    pub fn own(mut self, own: bool) -> Line {
        self.own = own;
        self
    }
}

pub fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Member {
    pub nick: String,
    /// Mode prefixes, most important first ("@+").
    pub prefix: String,
    pub away: bool,
    pub account: Option<String>,
    /// user@host, when known.
    pub host: Option<String>,
}

impl Member {
    pub fn new(nick: &str) -> Member {
        Member {
            nick: nick.to_string(),
            prefix: String::new(),
            away: false,
            account: None,
            host: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Ban {
    pub mask: String,
    pub set_by: String,
    /// Unix time, when the server said.
    pub time: Option<i64>,
}

/// A channel in a network's channel list (LIST).
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ChannelInfo {
    pub name: String,
    pub users: u32,
    pub topic: String,
}

#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum NetStatus {
    Disconnected,
    Connecting {
        host: String,
    },
    LoggingIn,
    Connected,
    WaitingToReconnect,
    /// The network is there (in The Lounge) but not connected to IRC.
    Offline,
}

/// What WHOIS (or WHOWAS) told about someone.
#[derive(Debug, Clone, Default, PartialEq, uniffi::Record)]
pub struct WhoisInfo {
    pub nick: String,
    /// Nobody by that name.
    pub error: bool,
    pub whowas: bool,
    pub ident: Option<String>,
    pub hostname: Option<String>,
    pub real_name: Option<String>,
    pub server: Option<String>,
    pub server_info: Option<String>,
    pub operator: Option<String>,
    pub idle: Option<i64>,
    pub logon: Option<i64>,
    pub channels: Option<String>,
    pub account: Option<String>,
    pub secure: bool,
    pub away: Option<String>,
    pub actual_host: Option<String>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct BufferInfo {
    pub id: u64,
    pub network: u64,
    pub name: String,
    pub kind: BufferKind,
    pub joined: bool,
    pub topic: String,
    pub topic_by: String,
    /// Muted on the backend's side (The Lounge); None: the backend has no say.
    pub muted: Option<bool>,
    /// Unread lines and highlights the backend counted before we came (The Lounge).
    pub unread: u32,
    pub highlights: u32,
    /// What to call the buffer, when its name is an id (Matrix: the room's name; the name
    /// is its room id). "": use the name.
    pub title: String,
    /// The group the buffer is shown in (Matrix: its space; "rooms" or "people" for rooms
    /// and private conversations outside a space). "": none.
    pub group: String,
    /// End-to-end encrypted (Matrix).
    pub encrypted: bool,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct NetworkInfo {
    pub id: u64,
    pub name: String,
    pub nick: String,
    pub status: NetStatus,
    /// The server window.
    pub server: u64,
}

#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum ModelEvent {
    NetworkAdded {
        network: NetworkInfo,
    },
    NetworkRemoved {
        network: u64,
    },
    /// Name, nick or status changed.
    NetworkChanged {
        network: NetworkInfo,
    },
    BufferAdded {
        buffer: BufferInfo,
    },
    BufferRemoved {
        buffer: u64,
    },
    /// Renamed, joined or left, or a new topic.
    BufferChanged {
        buffer: BufferInfo,
    },
    LineAdded {
        buffer: u64,
        line: Line,
    },
    /// A line changed (edited, deleted, reactions, decrypted): the whole line, same id.
    LineChanged {
        buffer: u64,
        line: Line,
    },
    /// Who is typing in a buffer now (by name), all of them; empty: nobody.
    Typing {
        buffer: u64,
        nicks: Vec<String>,
    },
    Cleared {
        buffer: u64,
    },
    /// The whole member list anew (after NAMES, or on leaving).
    MembersReset {
        buffer: u64,
        members: Vec<Member>,
    },
    /// Someone joined, or their modes, away state or account changed.
    MemberChanged {
        buffer: u64,
        member: Member,
    },
    MemberRemoved {
        buffer: u64,
        nick: String,
    },
    MemberRenamed {
        buffer: u64,
        old: String,
        new: String,
    },
    /// Someone (or we, own) is known by another nick now, on the whole network.
    NickChanged {
        network: u64,
        old: String,
        new: String,
        own: bool,
    },
    /// We found out someone's user@host.
    UserHost {
        network: u64,
        nick: String,
        host: String,
    },
    Whois {
        network: u64,
        info: WhoisInfo,
    },
    Bans {
        buffer: u64,
        bans: Vec<Ban>,
    },
    /// The network's channels, as request_channels asked (most people first).
    Channels {
        network: u64,
        channels: Vec<ChannelInfo>,
    },
    /// The server welcomed us: the app may send its own commands now ("perform").
    Welcome {
        network: u64,
    },
    /// We joined a channel.
    Joined {
        buffer: u64,
    },
    /// The backlog of a buffer comes now (lines with history set), then HistoryEnd.
    HistoryBegin {
        buffer: u64,
    },
    HistoryEnd {
        buffer: u64,
    },
    /// The backend asks to show this buffer (The Lounge: a query someone opened).
    WantOpen {
        buffer: u64,
    },
    /// Lines came in between others (older messages, Matrix): show the buffer anew.
    Rewritten {
        buffer: u64,
    },
}

#[uniffi::export(with_foreign)]
pub trait ModelListener: Send + Sync {
    fn on_model(&self, event: ModelEvent);
}

pub(crate) struct Buf {
    pub id: u64,
    pub net: u64,
    pub name: String,
    pub kind: BufferKind,
    pub joined: bool,
    pub topic: String,
    pub topic_by: String,
    pub members: HashMap<String, Member>,
    pub lines: VecDeque<Line>,
    pub muted: Option<bool>,
    pub unread: u32,
    pub highlights: u32,
    pub title: String,
    pub group: String,
    pub encrypted: bool,
}

impl Buf {
    fn info(&self) -> BufferInfo {
        BufferInfo {
            id: self.id,
            network: self.net,
            name: self.name.clone(),
            kind: self.kind,
            joined: self.joined,
            topic: self.topic.clone(),
            topic_by: self.topic_by.clone(),
            muted: self.muted,
            unread: self.unread,
            highlights: self.highlights,
            title: self.title.clone(),
            group: self.group.clone(),
            encrypted: self.encrypted,
        }
    }
}

pub(crate) struct Net {
    pub id: u64,
    pub name: String,
    pub nick: String,
    pub status: NetStatus,
    pub isupport: Arc<ISupport>,
    /// lower-case name -> buffer
    pub buffers: HashMap<String, u64>,
    pub server: u64,
}

impl Net {
    pub fn lower(&self, s: &str) -> String {
        self.isupport.lower(s.to_string())
    }
    pub fn is_self(&self, nick: &str) -> bool {
        !nick.is_empty() && self.lower(nick) == self.lower(&self.nick)
    }
    fn info(&self) -> NetworkInfo {
        NetworkInfo {
            id: self.id,
            name: self.name.clone(),
            nick: self.nick.clone(),
            status: self.status.clone(),
            server: self.server,
        }
    }
}

#[derive(Default)]
pub(crate) struct State {
    pub nets: HashMap<u64, Net>,
    pub bufs: HashMap<u64, Buf>,
}

/// Changes to the model, with the events they make; emitted when the edit is done.
pub(crate) struct Edit<'a> {
    pub st: MutexGuard<'a, State>,
    events: Vec<ModelEvent>,
    ids: &'a AtomicU64,
}

impl Edit<'_> {
    fn next_id(&self) -> u64 {
        self.ids.fetch_add(1, Ordering::Relaxed)
    }

    pub fn net(&self, net: u64) -> Option<&Net> {
        self.st.nets.get(&net)
    }

    pub fn add_network(&mut self, name: &str, nick: &str, isupport: Arc<ISupport>) -> u64 {
        let id = self.next_id();
        let server = self.next_id();
        self.st.nets.insert(
            id,
            Net {
                id,
                name: name.to_string(),
                nick: nick.to_string(),
                status: NetStatus::Disconnected,
                isupport,
                buffers: HashMap::new(),
                server,
            },
        );
        self.st.bufs.insert(
            server,
            Buf {
                id: server,
                net: id,
                name: name.to_string(),
                kind: BufferKind::Server,
                joined: true,
                topic: String::new(),
                topic_by: String::new(),
                members: HashMap::new(),
                lines: VecDeque::new(),
                muted: None,
                unread: 0,
                highlights: 0,
                title: String::new(),
                group: String::new(),
                encrypted: false,
            },
        );
        let info = self.st.nets[&id].info();
        self.events.push(ModelEvent::NetworkAdded { network: info });
        self.events.push(ModelEvent::BufferAdded {
            buffer: self.st.bufs[&server].info(),
        });
        id
    }

    pub fn remove_network(&mut self, net: u64) {
        if let Some(n) = self.st.nets.remove(&net) {
            for b in n.buffers.values().chain([&n.server]) {
                self.st.bufs.remove(b);
            }
            self.events
                .push(ModelEvent::NetworkRemoved { network: net });
        }
    }

    fn net_changed(&mut self, net: u64) {
        if let Some(n) = self.st.nets.get(&net) {
            self.events
                .push(ModelEvent::NetworkChanged { network: n.info() });
        }
    }

    pub fn set_status(&mut self, net: u64, status: NetStatus) {
        if let Some(n) = self.st.nets.get_mut(&net)
            && n.status != status
        {
            n.status = status;
            self.net_changed(net);
        }
    }

    pub fn set_net_name(&mut self, net: u64, name: &str) {
        let server = match self.st.nets.get_mut(&net) {
            Some(n) if n.name != name => {
                n.name = name.to_string();
                n.server
            }
            _ => return,
        };
        self.net_changed(net);
        if let Some(b) = self.st.bufs.get_mut(&server) {
            b.name = name.to_string();
        }
        self.buf_changed(server);
    }

    /// Our own nick, as the server says (no line).
    pub fn set_own_nick(&mut self, net: u64, nick: &str) {
        if let Some(n) = self.st.nets.get_mut(&net)
            && n.nick != nick
        {
            n.nick = nick.to_string();
            self.net_changed(net);
        }
    }

    pub fn server(&self, net: u64) -> u64 {
        self.st.nets.get(&net).map(|n| n.server).unwrap_or(0)
    }

    pub fn find(&self, net: u64, name: &str) -> Option<u64> {
        let n = self.st.nets.get(&net)?;
        n.buffers.get(&n.lower(name)).copied()
    }

    /// The buffer called name, made if there is none.
    pub fn buffer(&mut self, net: u64, name: &str, kind: BufferKind) -> u64 {
        if let Some(b) = self.find(net, name) {
            return b;
        }
        let id = self.next_id();
        let Some(n) = self.st.nets.get_mut(&net) else {
            return 0;
        };
        n.buffers.insert(n.isupport.lower(name.to_string()), id);
        let b = Buf {
            id,
            net,
            name: name.to_string(),
            kind,
            joined: kind != BufferKind::Channel,
            topic: String::new(),
            topic_by: String::new(),
            members: HashMap::new(),
            lines: VecDeque::new(),
            muted: None,
            unread: 0,
            highlights: 0,
            title: String::new(),
            group: String::new(),
            encrypted: false,
        };
        self.events
            .push(ModelEvent::BufferAdded { buffer: b.info() });
        self.st.bufs.insert(id, b);
        id
    }

    pub fn remove_buffer(&mut self, buf: u64) {
        let Some(b) = self.st.bufs.get(&buf) else {
            return;
        };
        if b.kind == BufferKind::Server {
            return;
        }
        let (net, key) = (b.net, b.name.clone());
        if let Some(n) = self.st.nets.get_mut(&net) {
            let key = n.isupport.lower(key);
            n.buffers.remove(&key);
        }
        self.st.bufs.remove(&buf);
        self.events.push(ModelEvent::BufferRemoved { buffer: buf });
    }

    pub fn rename_buffer(&mut self, buf: u64, new: &str) {
        let Some(b) = self.st.bufs.get_mut(&buf) else {
            return;
        };
        let old = std::mem::replace(&mut b.name, new.to_string());
        let net = b.net;
        if let Some(n) = self.st.nets.get_mut(&net) {
            let (o, w) = (n.isupport.lower(old), n.isupport.lower(new.to_string()));
            n.buffers.remove(&o);
            n.buffers.insert(w, buf);
        }
        self.buf_changed(buf);
    }

    fn buf_changed(&mut self, buf: u64) {
        if let Some(b) = self.st.bufs.get(&buf) {
            self.events
                .push(ModelEvent::BufferChanged { buffer: b.info() });
        }
    }

    pub fn set_joined(&mut self, buf: u64, joined: bool) {
        if let Some(b) = self.st.bufs.get_mut(&buf) {
            b.joined = joined;
            if !joined {
                b.members.clear();
            }
        }
        self.buf_changed(buf);
        if !joined {
            self.events.push(ModelEvent::MembersReset {
                buffer: buf,
                members: Vec::new(),
            });
        }
    }

    pub fn set_topic(&mut self, buf: u64, topic: &str, by: Option<&str>) {
        if let Some(b) = self.st.bufs.get_mut(&buf) {
            b.topic = topic.to_string();
            if let Some(by) = by {
                b.topic_by = by.to_string();
            }
        }
        self.buf_changed(buf);
    }

    /// Muted, and unread counts, as the backend says.
    pub fn set_counts(
        &mut self,
        buf: u64,
        muted: Option<bool>,
        unread: Option<u32>,
        highlights: Option<u32>,
    ) {
        if let Some(b) = self.st.bufs.get_mut(&buf) {
            b.muted = muted.or(b.muted);
            if let Some(u) = unread {
                b.unread = u;
            }
            if let Some(h) = highlights {
                b.highlights = h;
            }
        }
        self.buf_changed(buf);
    }

    pub fn set_topic_by(&mut self, buf: u64, by: &str) {
        if let Some(b) = self.st.bufs.get_mut(&buf) {
            b.topic_by = by.to_string();
        }
    }

    pub fn add_line(&mut self, buf: u64, mut line: Line) {
        let Some(b) = self.st.bufs.get_mut(&buf) else {
            return;
        };
        line.id = self.ids.fetch_add(1, Ordering::Relaxed);
        b.lines.push_back(line.clone());
        while b.lines.len() > MAX_LINES {
            b.lines.pop_front();
        }
        self.events
            .push(ModelEvent::LineAdded { buffer: buf, line });
    }

    /// A line older than the last one, put in its place by time; nobody hears of it (emit
    /// Rewritten when done). The line as kept, with its id.
    pub fn insert_line(&mut self, buf: u64, mut line: Line) -> Option<Line> {
        let b = self.st.bufs.get_mut(&buf)?;
        line.id = self.ids.fetch_add(1, Ordering::Relaxed);
        let at = b.lines.partition_point(|l| l.time <= line.time);
        b.lines.insert(at, line.clone());
        while b.lines.len() > MAX_LINES {
            b.lines.pop_front();
        }
        Some(line)
    }

    /// Change a line that is there; the app hears LineChanged. false: no such line.
    pub fn change_line(&mut self, buf: u64, id: u64, f: impl FnOnce(&mut Line)) -> bool {
        let Some(b) = self.st.bufs.get_mut(&buf) else {
            return false;
        };
        let Some(line) = b.lines.iter_mut().rev().find(|l| l.id == id) else {
            return false;
        };
        f(line);
        let line = line.clone();
        self.events
            .push(ModelEvent::LineChanged { buffer: buf, line });
        true
    }

    /// The title, group and encryption of a buffer (Matrix rooms).
    pub fn set_room(&mut self, buf: u64, title: &str, group: &str, encrypted: bool) {
        let Some(b) = self.st.bufs.get_mut(&buf) else {
            return;
        };
        if b.title == title && b.group == group && b.encrypted == encrypted {
            return;
        }
        b.title = title.to_string();
        b.group = group.to_string();
        b.encrypted = encrypted;
        self.buf_changed(buf);
    }

    pub fn clear(&mut self, buf: u64) {
        if let Some(b) = self.st.bufs.get_mut(&buf) {
            b.lines.clear();
            self.events.push(ModelEvent::Cleared { buffer: buf });
        }
    }

    fn key(&self, buf: u64, nick: &str) -> Option<String> {
        let b = self.st.bufs.get(&buf)?;
        Some(self.st.nets.get(&b.net)?.lower(nick))
    }

    /// Change (or add) a member quietly: put_members/members_changed tell the app.
    pub fn upsert_member(&mut self, buf: u64, m: Member, announce: bool) {
        let Some(key) = self.key(buf, &m.nick) else {
            return;
        };
        let Some(b) = self.st.bufs.get_mut(&buf) else {
            return;
        };
        let merged = match b.members.get(&key) {
            Some(old) => Member {
                nick: m.nick,
                prefix: if m.prefix.is_empty() {
                    old.prefix.clone()
                } else {
                    m.prefix
                },
                away: m.away || old.away,
                account: m.account.or_else(|| old.account.clone()),
                host: m.host.or_else(|| old.host.clone()),
            },
            None => m,
        };
        b.members.insert(key, merged.clone());
        if announce {
            self.events.push(ModelEvent::MemberChanged {
                buffer: buf,
                member: merged,
            });
        }
    }

    /// Change a member with f; tells the app when f returns true.
    pub fn change_member(
        &mut self,
        buf: u64,
        nick: &str,
        f: impl FnOnce(&mut Member) -> bool,
    ) -> bool {
        let Some(key) = self.key(buf, nick) else {
            return false;
        };
        let Some(m) = self
            .st
            .bufs
            .get_mut(&buf)
            .and_then(|b| b.members.get_mut(&key))
        else {
            return false;
        };
        if f(m) {
            let m = m.clone();
            self.events.push(ModelEvent::MemberChanged {
                buffer: buf,
                member: m,
            });
            return true;
        }
        false
    }

    pub fn remove_member(&mut self, buf: u64, nick: &str) -> bool {
        let Some(key) = self.key(buf, nick) else {
            return false;
        };
        let gone = self
            .st
            .bufs
            .get_mut(&buf)
            .and_then(|b| b.members.remove(&key));
        if let Some(m) = gone {
            self.events.push(ModelEvent::MemberRemoved {
                buffer: buf,
                nick: m.nick,
            });
            return true;
        }
        false
    }

    pub fn rename_member(&mut self, buf: u64, old: &str, new: &str) -> bool {
        let (Some(ko), Some(kn)) = (self.key(buf, old), self.key(buf, new)) else {
            return false;
        };
        let Some(b) = self.st.bufs.get_mut(&buf) else {
            return false;
        };
        if let Some(mut m) = b.members.remove(&ko) {
            m.nick = new.to_string();
            b.members.insert(kn, m);
            self.events.push(ModelEvent::MemberRenamed {
                buffer: buf,
                old: old.to_string(),
                new: new.to_string(),
            });
            return true;
        }
        false
    }

    pub fn clear_members(&mut self, buf: u64) {
        if let Some(b) = self.st.bufs.get_mut(&buf) {
            b.members.clear();
        }
    }

    /// Tell the app the whole member list.
    pub fn members_reset(&mut self, buf: u64) {
        if let Some(b) = self.st.bufs.get(&buf) {
            let members = b.members.values().cloned().collect();
            self.events.push(ModelEvent::MembersReset {
                buffer: buf,
                members,
            });
        }
    }

    pub fn buffers_of(&self, net: u64) -> Vec<u64> {
        let Some(n) = self.st.nets.get(&net) else {
            return Vec::new();
        };
        let mut v: Vec<u64> = n.buffers.values().copied().collect();
        v.sort();
        v.insert(0, n.server);
        v
    }

    pub fn emit(&mut self, e: ModelEvent) {
        self.events.push(e);
    }
}

/// All networks and what is in them.
#[derive(uniffi::Object)]
pub struct Session {
    state: Mutex<State>,
    ids: AtomicU64,
    listener: Arc<dyn ModelListener>,
    /// Edits emit in the order they were made: one at a time.
    emitting: Mutex<()>,
}

impl Session {
    /// Change the model; the events go out when f is done (not under the lock of the state).
    pub(crate) fn edit<R>(&self, f: impl FnOnce(&mut Edit) -> R) -> R {
        let _order = self.emitting.lock().unwrap_or_else(|e| e.into_inner());
        let (r, events) = {
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let mut e = Edit {
                st,
                events: Vec::new(),
                ids: &self.ids,
            };
            let r = f(&mut e);
            (r, std::mem::take(&mut e.events))
        };
        for ev in events {
            self.listener.on_model(ev);
        }
        r
    }

    pub(crate) fn read<R>(&self, f: impl FnOnce(&State) -> R) -> R {
        f(&self.state.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

#[uniffi::export]
impl Session {
    #[uniffi::constructor]
    pub fn new(listener: Arc<dyn ModelListener>) -> Arc<Self> {
        Arc::new(Session {
            state: Mutex::new(State::default()),
            ids: AtomicU64::new(1),
            listener,
            emitting: Mutex::new(()),
        })
    }

    pub fn networks(&self) -> Vec<NetworkInfo> {
        self.read(|s| {
            let mut v: Vec<NetworkInfo> = s.nets.values().map(Net::info).collect();
            v.sort_by_key(|n| n.id);
            v
        })
    }

    pub fn buffers(&self, network: u64) -> Vec<BufferInfo> {
        self.read(|s| {
            let Some(n) = s.nets.get(&network) else {
                return Vec::new();
            };
            let mut v: Vec<BufferInfo> = n
                .buffers
                .values()
                .chain([&n.server])
                .filter_map(|b| s.bufs.get(b))
                .map(Buf::info)
                .collect();
            v.sort_by_key(|b| b.id);
            v
        })
    }

    pub fn buffer(&self, buffer: u64) -> Option<BufferInfo> {
        self.read(|s| s.bufs.get(&buffer).map(Buf::info))
    }

    /// The last `count` lines of a buffer, oldest first.
    pub fn lines(&self, buffer: u64, count: u32) -> Vec<Line> {
        self.read(|s| {
            let Some(b) = s.bufs.get(&buffer) else {
                return Vec::new();
            };
            let skip = b.lines.len().saturating_sub(count as usize);
            b.lines.iter().skip(skip).cloned().collect()
        })
    }

    pub fn members(&self, buffer: u64) -> Vec<Member> {
        self.read(|s| {
            s.bufs
                .get(&buffer)
                .map(|b| b.members.values().cloned().collect())
                .unwrap_or_default()
        })
    }

    /// The network's ISUPPORT: what its server supports, its case mapping.
    pub fn isupport(&self, network: u64) -> Option<Arc<ISupport>> {
        self.read(|s| s.nets.get(&network).map(|n| n.isupport.clone()))
    }

    /// A line of the app's own (help, an error) in a buffer.
    pub fn add_line(
        &self,
        buffer: u64,
        kind: LineKind,
        text: String,
        code: String,
        args: Vec<String>,
    ) {
        self.edit(|e| {
            e.add_line(
                buffer,
                Line {
                    code,
                    args,
                    ..Line::new(kind, "", &text)
                },
            )
        });
    }

    pub fn clear(&self, buffer: u64) {
        self.edit(|e| e.clear(buffer));
    }
}
