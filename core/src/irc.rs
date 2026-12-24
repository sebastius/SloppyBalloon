//! An IRC network: a [`Connection`] whose messages change the [`Session`]'s model. Channels,
//! members and their modes, topics, nick changes, WHOIS answers and ban lists are kept here;
//! the app is told what changed and sends its commands through this.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, Weak};

use crate::commands::{self, Input};
use crate::conn::{ConnConfig, ConnEvent, ConnListener, Connection, LostReason};
use crate::format::{split_utf8, strip};
use crate::model::{
    Ban, BufferKind, ChannelInfo, Edit, Line, LineKind, Member, ModelEvent, NetStatus, Session,
    WhoisInfo,
};
use crate::proto::{ISupport, Message, build, server_time};

/// The most channels kept from a channel list (big networks have tens of thousands).
const MAX_CHANNELS: usize = 20000;

#[derive(Debug, Clone, uniffi::Record)]
pub struct IrcConfig {
    pub conn: ConnConfig,
    /// The network's name as the user gave it; none: the server's own (ISUPPORT NETWORK), or the host.
    #[uniffi(default = None)]
    pub name: Option<String>,
    /// Channels to join after logging in: "#chan" or "#chan key".
    #[uniffi(default = [])]
    pub autojoin: Vec<String>,
    #[uniffi(default = true)]
    pub show_motd: bool,
    /// Words that make a line a highlight, besides our nick.
    #[uniffi(default = [])]
    pub highlight_words: Vec<String>,
    /// Our answer to CTCP VERSION.
    #[uniffi(default = "Sloppy Balloon")]
    pub version: String,
    /// People to ignore (nick!user@host masks): their messages, notices, CTCP and
    /// invitations do not show.
    #[uniffi(default = [])]
    pub ignore: Vec<String>,
}

#[derive(Default)]
struct State {
    names_pending: HashSet<u64>,
    bans_pending: HashMap<u64, Vec<Ban>>,
    /// The channel list being received (request_channels), not shown as lines.
    channels_pending: Option<Vec<ChannelInfo>>,
    host_lookups: HashSet<String>,
    whois: HashMap<String, WhoisInfo>,
    whois_target: Option<u64>,
    channel_keys: HashMap<String, String>,
    /// The buffer the user looks at (where notices from people go when there is no query).
    active: Option<u64>,
}

struct Inner {
    session: Arc<Session>,
    net: u64,
    cfg: Mutex<IrcConfig>,
    state: Mutex<State>,
    conn: Mutex<Option<Arc<Connection>>>,
}

/// One IRC network of the session.
#[derive(uniffi::Object)]
pub struct IrcNetwork {
    inner: Arc<Inner>,
}

struct Listener(Weak<Inner>);

impl ConnListener for Listener {
    fn on_event(&self, event: ConnEvent) {
        if let Some(inner) = self.0.upgrade() {
            inner.on_conn(event);
        }
    }
}

fn nick_of(prefix: &Option<String>) -> &str {
    prefix
        .as_deref()
        .map(|p| p.split('!').next().unwrap_or(p))
        .unwrap_or("")
}

fn userhost_of(prefix: &Option<String>) -> Option<String> {
    prefix
        .as_deref()
        .and_then(|p| p.split_once('!'))
        .map(|(_, uh)| uh.to_string())
}

fn time_of(m: &Message) -> Option<f64> {
    m.tags.get("time").and_then(|t| server_time(t.clone()))
}

fn param(m: &Message, i: usize) -> &str {
    m.params.get(i).map(String::as_str).unwrap_or("")
}

/// Is text about us: our nick, or one of the words, as a word of its own?
pub(crate) fn is_highlight(isupport: &ISupport, nick: &str, words: &[String], text: &str) -> bool {
    if nick.is_empty() {
        return false;
    }
    let low: Vec<char> = isupport.lower(strip(text.to_string())).chars().collect();
    let part = |c: char| c.is_alphanumeric() || "_-[]\\`^{}|".contains(c);
    for w in std::iter::once(nick)
        .chain(words.iter().map(String::as_str))
        .filter(|w| !w.is_empty())
    {
        let w: Vec<char> = isupport.lower(w.to_string()).chars().collect();
        if w.len() > low.len() {
            continue;
        }
        for i in 0..=low.len() - w.len() {
            if low[i..i + w.len()] == w[..]
                && (i == 0 || !part(low[i - 1]))
                && (i + w.len() == low.len() || !part(low[i + w.len()]))
            {
                return true;
            }
        }
    }
    false
}

#[uniffi::export]
impl IrcNetwork {
    /// The network appears in the session at once; connect() to go online.
    #[uniffi::constructor]
    pub fn new(session: Arc<Session>, config: IrcConfig) -> Arc<Self> {
        let name = config
            .name
            .clone()
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| config.conn.host.clone());
        let nick = config.conn.nick.clone();
        let net = session.edit(|e| e.add_network(&name, &nick, ISupport::new()));
        let inner = Arc::new(Inner {
            session,
            net,
            cfg: Mutex::new(config),
            state: Mutex::new(State::default()),
            conn: Mutex::new(None),
        });
        Arc::new(IrcNetwork { inner })
    }

    /// The network's id in the session.
    pub fn id(&self) -> u64 {
        self.inner.net
    }

    pub fn connect(&self) {
        let cfg = self.inner.cfg().conn;
        let mut c = self.inner.conn.lock().unwrap_or_else(|e| e.into_inner());
        match c.as_ref() {
            Some(conn) => conn.set_config(cfg),
            None => {
                *c = Some(Connection::new(
                    cfg,
                    Arc::new(Listener(Arc::downgrade(&self.inner))),
                ))
            }
        }
        let conn = c.clone();
        drop(c);
        if let Some(conn) = conn {
            conn.connect();
        }
    }

    /// With a reason: say QUIT first. reconnect: connect again after.
    pub fn disconnect(&self, reason: Option<String>, reconnect: bool) {
        if let Some(c) = self.inner.connection() {
            c.disconnect(reason, reconnect);
        }
    }

    /// Take the network out of the session (after disconnect()).
    pub fn remove(&self) {
        self.disconnect(None, false);
        self.inner
            .session
            .edit(|e| e.remove_network(self.inner.net));
    }

    /// New settings: the name, the highlight words and such at once; the connection's at the next login.
    pub fn set_config(&self, config: IrcConfig) {
        if let Some(name) = config.name.clone().filter(|n| !n.is_empty()) {
            self.inner
                .session
                .edit(|e| e.set_net_name(self.inner.net, &name));
        }
        *self.inner.cfg.lock().unwrap_or_else(|e| e.into_inner()) = config;
    }

    pub fn is_connected(&self) -> bool {
        self.inner.connection().is_some_and(|c| c.is_connected())
    }

    pub fn is_registered(&self) -> bool {
        self.inner.connection().is_some_and(|c| c.is_registered())
    }

    pub fn caps(&self) -> Vec<String> {
        self.inner
            .connection()
            .map(|c| c.caps())
            .unwrap_or_default()
    }

    /// A raw line, with flood control.
    pub fn send(&self, line: String) {
        self.inner.send(line);
    }

    /// A raw line, past the flood control.
    pub fn send_now(&self, line: String) {
        if let Some(c) = self.inner.connection() {
            c.send_now(line);
        }
    }

    /// The buffer the user looks at; None: none of this network's.
    pub fn set_active(&self, buffer: Option<u64>) {
        self.inner.state().active = buffer;
    }

    /// Say text in a channel or query (split into lines the server takes); action: /me.
    pub fn say(&self, buffer: u64, text: String, action: bool) {
        let inner = &self.inner;
        let Some(b) = inner.session.buffer(buffer) else {
            return;
        };
        if b.kind == BufferKind::Server {
            inner
                .session
                .edit(|e| e.add_line(buffer, Line::coded(LineKind::Error, "no-talk-here", vec![])));
            return;
        }
        self.msg_to(
            buffer,
            &b.name,
            text,
            if action {
                LineKind::Action
            } else {
                LineKind::Privmsg
            },
        );
    }

    /// /msg and /notice: to target; shown in its buffer (a query is opened for a /msg to a person).
    pub fn message(&self, target: String, text: String, notice: bool) {
        let inner = &self.inner;
        let is_chan = inner.isupport().is_channel(target.clone());
        let buf = inner.session.edit(|e| {
            if notice || target.contains(['*', '$', '.']) && !is_chan {
                e.find(inner.net, &target)
                    .unwrap_or_else(|| e.server(inner.net))
            } else if is_chan {
                e.find(inner.net, &target)
                    .unwrap_or_else(|| e.server(inner.net))
            } else {
                e.buffer(inner.net, &target, BufferKind::Query)
            }
        });
        self.msg_to(
            buf,
            &target,
            text,
            if notice {
                LineKind::Notice
            } else {
                LineKind::Privmsg
            },
        );
    }

    /// Open (or find) the query with nick; its buffer.
    pub fn open_query(&self, nick: String) -> u64 {
        self.inner
            .session
            .edit(|e| e.buffer(self.inner.net, &nick, BufferKind::Query))
    }

    /// Join a channel (its key remembered for rejoining); its buffer.
    pub fn join(&self, channel: String, key: Option<String>) -> u64 {
        let inner = &self.inner;
        let lower = inner.isupport().lower(channel.clone());
        match key.clone().filter(|k| !k.is_empty()) {
            Some(k) => {
                inner.state().channel_keys.insert(lower, k);
            }
            None => {
                inner.state().channel_keys.remove(&lower);
            }
        }
        let line = match key.filter(|k| !k.is_empty()) {
            Some(k) => build("JOIN".into(), vec![channel.clone(), k]),
            None => build("JOIN".into(), vec![channel.clone()]),
        };
        if let Ok(l) = line {
            inner.send(l);
        }
        inner
            .session
            .edit(|e| e.buffer(inner.net, &channel, BufferKind::Channel))
    }

    /// Close a buffer: leave the channel first (with a reason), or forget the query.
    pub fn close(&self, buffer: u64, reason: Option<String>) {
        let inner = &self.inner;
        let Some(b) = inner.session.buffer(buffer) else {
            return;
        };
        match b.kind {
            BufferKind::Server => return,
            BufferKind::Channel if b.joined => {
                let mut p = vec![b.name.clone()];
                p.extend(reason.filter(|r| !r.is_empty()));
                if let Ok(l) = build("PART".into(), p) {
                    inner.send(l);
                }
            }
            _ => {}
        }
        inner.session.edit(|e| e.remove_buffer(buffer));
    }

    /// Ask the server who nick is; the answer comes as a Whois event (and lines in buffer).
    pub fn whois(&self, nick: String, buffer: Option<u64>, whowas: bool) {
        let inner = &self.inner;
        let key = inner.isupport().lower(nick.clone());
        {
            let mut st = inner.state();
            st.whois.insert(
                key,
                WhoisInfo {
                    nick: nick.clone(),
                    ..WhoisInfo::default()
                },
            );
            st.whois_target = buffer;
        }
        if let Ok(l) = build(if whowas { "WHOWAS" } else { "WHOIS" }.into(), vec![nick]) {
            inner.send(l);
        }
    }

    /// Find out nick's user@host without a word in any window (USERHOST); a UserHost event.
    pub fn lookup_host(&self, nick: String) {
        let key = self.inner.isupport().lower(nick.clone());
        self.inner.state().host_lookups.insert(key);
        if let Ok(l) = build("USERHOST".into(), vec![nick]) {
            self.inner.send(l);
        }
    }

    /// A line typed in buffer: a /command (carried out here) or a message.
    pub fn input(&self, buffer: u64, text: String) -> Input {
        let inner = &self.inner;
        let Some(buf) = inner.session.buffer(buffer) else {
            return Input::Done;
        };
        let Some((cmd, rest)) = commands::split(&text) else {
            if !text.is_empty() {
                self.say(buffer, commands::message(&text).to_string(), false);
            }
            return Input::Done;
        };
        let isup = inner.isupport();
        let own = inner
            .session
            .read(|s| s.nets.get(&inner.net).map(|n| n.nick.clone()))
            .unwrap_or_default();
        let args: Vec<&str> = rest.split_whitespace().collect();
        let first = args.first().copied().unwrap_or("");
        let rest1 = commands::after_first(rest);
        let send = |cmd: &str, params: Vec<String>| {
            if let Ok(l) = build(cmd.into(), params) {
                inner.send(l);
            }
        };
        let line = |b: u64, l: Line| inner.session.edit(|e| e.add_line(b, l));
        let server = buf.network;
        let server_buf = inner
            .session
            .read(|s| s.nets.get(&server).map(|n| n.server))
            .unwrap_or(buffer);
        // the channel a command is about: named first, or the buffer's
        let chan_arg = || {
            if isup.is_channel(first.to_string()) {
                (first.to_string(), rest1.to_string())
            } else {
                (buf.name.clone(), rest.trim().to_string())
            }
        };
        match cmd.as_str() {
            "me" | "action" => self.say(buffer, rest.to_string(), true),
            "join" | "j" if !args.is_empty() => {
                let chan = if isup.is_channel(first.to_string()) {
                    first.to_string()
                } else {
                    format!("#{first}")
                };
                let b = self.join(chan, args.get(1).map(|k| k.to_string()));
                return Input::Open { buffer: b };
            }
            "part" | "leave" => {
                let (chan, why) = chan_arg();
                let mut p = vec![chan];
                p.extend(Some(why).filter(|w| !w.is_empty()));
                send("PART", p);
            }
            "cycle" | "rejoin" => {
                send("PART", vec![buf.name.clone()]);
                send("JOIN", vec![buf.name.clone()]);
            }
            "msg" | "m" if args.len() >= 2 => {
                let low = isup.lower(first.to_string());
                if ["nickserv", "chanserv", "memoserv", "operserv", "hostserv"]
                    .contains(&low.as_str())
                    || first.starts_with('*')
                {
                    // to services, quietly: no query window
                    send("PRIVMSG", vec![first.to_string(), rest1.to_string()]);
                    let mut l = Line::coded(
                        LineKind::Info,
                        "sent",
                        vec![first.to_string(), rest1.to_string()],
                    );
                    l.nick = own.clone();
                    line(server_buf, l);
                } else {
                    self.message(first.to_string(), rest1.to_string(), false);
                }
            }
            "query" | "q" if !args.is_empty() => {
                let q = self.open_query(first.to_string());
                if !rest1.is_empty() {
                    self.say(q, rest1.to_string(), false);
                }
                return Input::Open { buffer: q };
            }
            "notice" if args.len() >= 2 => {
                send("NOTICE", vec![first.to_string(), rest1.to_string()]);
                line(
                    buffer,
                    Line::new(LineKind::Notice, &own, &format!("{first}: {rest1}")).own(true),
                );
            }
            "nick" if !args.is_empty() => {
                send("NICK", vec![first.to_string()]);
                if !self.is_registered() {
                    inner
                        .cfg
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .conn
                        .nick = first.to_string();
                    return Input::Nick {
                        nick: first.to_string(),
                    };
                }
            }
            "topic" => {
                let (chan, t) = chan_arg();
                let mut p = vec![chan];
                p.extend(Some(t).filter(|t| !t.is_empty()));
                send("TOPIC", p);
            }
            "quote" | "raw" => inner.send(rest.to_string()),
            "whois" | "wi" | "whowas" if !args.is_empty() => {
                let nick = args[args.len() - 1].to_string();
                self.whois(nick.clone(), Some(buffer), cmd == "whowas");
                return Input::Whois { nick };
            }
            "mode" => {
                let mut p: Vec<String> = args.iter().map(|a| a.to_string()).collect();
                if args.is_empty()
                    || !(isup.is_channel(first.to_string())
                        || isup.lower(first.to_string()) == isup.lower(own.clone()))
                {
                    p.insert(0, buf.name.clone());
                }
                send("MODE", p);
            }
            "op" | "deop" | "voice" | "devoice" if !args.is_empty() => {
                let add = !cmd.starts_with("de");
                let mode = if cmd.ends_with("op") { 'o' } else { 'v' };
                let members = inner.session.members(buffer);
                let nicks = commands::expand_nicks(&members, &isup, &own, &args, mode, add);
                if nicks.is_empty() {
                    line(
                        buffer,
                        Line::coded(LineKind::Info, "no-one-for-mode", vec![]),
                    );
                }
                let per = isup
                    .raw("MODES".into())
                    .and_then(|m| m.parse::<usize>().ok())
                    .unwrap_or(3)
                    .max(1);
                for part in nicks.chunks(per) {
                    let flags = format!(
                        "{}{}",
                        if add { '+' } else { '-' },
                        mode.to_string().repeat(part.len())
                    );
                    let mut p = vec![buf.name.clone(), flags];
                    p.extend(part.iter().cloned());
                    send("MODE", p);
                }
            }
            "kick" if !args.is_empty() => {
                let why = if rest1.is_empty() {
                    own.clone()
                } else {
                    rest1.to_string()
                };
                send("KICK", vec![buf.name.clone(), first.to_string(), why]);
            }
            "ban" if !args.is_empty() => {
                let mask = if first.contains(['!', '@']) {
                    first.to_string()
                } else {
                    format!("{first}!*@*")
                };
                send("MODE", vec![buf.name.clone(), "+b".into(), mask]);
            }
            "banlist" | "bans" if buf.kind == BufferKind::Channel => return Input::Bans { buffer },
            "invite" if !args.is_empty() => {
                send(
                    "INVITE",
                    vec![
                        first.to_string(),
                        args.get(1)
                            .map(|c| c.to_string())
                            .unwrap_or(buf.name.clone()),
                    ],
                );
            }
            "away" => {
                if rest.trim().is_empty() {
                    inner.send("AWAY".into());
                } else {
                    send("AWAY", vec![rest.to_string()]);
                }
            }
            "back" => inner.send("AWAY".into()),
            "names" => send(
                "NAMES",
                vec![if first.is_empty() {
                    buf.name.clone()
                } else {
                    first.to_string()
                }],
            ),
            "ctcp" if !args.is_empty() => {
                let what: Vec<String> = args[1..]
                    .iter()
                    .enumerate()
                    .map(|(i, a)| {
                        if i == 0 {
                            a.to_uppercase()
                        } else {
                            a.to_string()
                        }
                    })
                    .collect();
                send(
                    "PRIVMSG",
                    vec![first.to_string(), format!("\x01{}\x01", what.join(" "))],
                );
            }
            "ping" if !args.is_empty() => {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                send(
                    "PRIVMSG",
                    vec![first.to_string(), format!("\x01PING {now}\x01")],
                );
            }
            "list" => send("LIST", args.iter().map(|a| a.to_string()).collect()),
            "quit" | "disconnect" => {
                let why = if rest.trim().is_empty() {
                    "Sloppy Balloon".to_string()
                } else {
                    rest.to_string()
                };
                self.disconnect(Some(why), false);
            }
            "connect" | "reconnect" | "server" => {
                if self.is_connected() {
                    self.disconnect(Some("Reconnecting".into()), false);
                }
                self.connect();
            }
            "close" | "wc" => return Input::Close { buffer },
            "clear" => {
                inner.session.clear(buffer);
                return Input::Clear { buffer };
            }
            "appear" | "appears" | "look" | "avatar" => {
                return Input::Appear {
                    buffer,
                    character: rest.trim().to_string(),
                };
            }
            "help" => line(buffer, Line::coded(LineKind::Info, "help", vec![])),
            "ignore" | "unignore" => {
                let on = cmd == "ignore";
                let mut cfg = inner.cfg.lock().unwrap_or_else(|e| e.into_inner());
                if first.is_empty() {
                    let l = if cfg.ignore.is_empty() {
                        Line::coded(LineKind::Info, "ignore-none", vec![])
                    } else {
                        Line::coded(LineKind::Info, "ignore-list", vec![cfg.ignore.join(", ")])
                    };
                    drop(cfg);
                    line(buffer, l);
                    return Input::Done;
                }
                let mask = crate::ignore::mask_for(first);
                let low = |m: &str| isup.lower(m.to_string());
                let had = cfg.ignore.iter().any(|m| low(m) == low(&mask));
                if on && !had {
                    cfg.ignore.push(mask.clone());
                } else if !on {
                    cfg.ignore.retain(|m| low(m) != low(&mask));
                }
                let masks = cfg.ignore.clone();
                drop(cfg);
                let code = match (on, had) {
                    (true, _) => "ignoring",
                    (false, true) => "not-ignoring",
                    (false, false) => "was-not-ignored",
                };
                line(buffer, Line::coded(LineKind::Info, code, vec![mask]));
                return Input::Ignore {
                    network: server,
                    masks,
                };
            }
            // unknown (or without what it needs): as a raw command, as most clients do
            _ => inner.send(text[1..].to_string()),
        }
        Input::Done
    }

    /// Ask for the network's channels; a Channels event when the list is in.
    pub fn request_channels(&self) {
        self.inner.state().channels_pending = Some(Vec::new());
        self.inner.send("LIST".into());
    }

    /// Ask for a channel's ban list; a Bans event.
    pub fn request_bans(&self, buffer: u64) {
        if let Some(b) = self.inner.session.buffer(buffer) {
            self.inner.state().bans_pending.insert(buffer, Vec::new());
            self.inner.send(format!("MODE {} +b", b.name));
        }
    }
}

impl IrcNetwork {
    fn msg_to(&self, buffer: u64, target: &str, text: String, kind: LineKind) {
        let inner = &self.inner;
        if !inner.connection().is_some_and(|c| c.is_connected()) {
            inner.session.edit(|e| {
                e.add_line(
                    buffer,
                    Line::coded(LineKind::Error, "not-connected", vec![]),
                )
            });
            return;
        }
        let own = inner
            .session
            .read(|s| s.nets.get(&inner.net).map(|n| n.nick.clone()))
            .unwrap_or_default();
        let room = 400usize
            .saturating_sub(target.len() + own.len() + 80)
            .max(100);
        for piece in split_utf8(text, room as u32) {
            let (cmd, body) = match kind {
                LineKind::Action => ("PRIVMSG", format!("\x01ACTION {piece}\x01")),
                LineKind::Notice => ("NOTICE", piece.clone()),
                _ => ("PRIVMSG", piece.clone()),
            };
            if let Ok(l) = build(cmd.into(), vec![target.to_string(), body]) {
                inner.send(l);
            }
            inner
                .session
                .edit(|e| e.add_line(buffer, Line::new(kind, &own, &piece).own(true)));
        }
    }
}

impl Inner {
    fn cfg(&self) -> IrcConfig {
        self.cfg.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn connection(&self) -> Option<Arc<Connection>> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    fn isupport(&self) -> Arc<ISupport> {
        self.session.isupport(self.net).unwrap_or_default()
    }
    fn send(&self, line: String) {
        if let Some(c) = self.connection() {
            c.send(line);
        }
    }

    fn on_conn(&self, ev: ConnEvent) {
        let net = self.net;
        let info = |e: &mut Edit, kind: LineKind, code: &str, args: Vec<String>| {
            let s = e.server(net);
            e.add_line(s, Line::coded(kind, code, args));
        };
        match ev {
            ConnEvent::Message { message } => self.on_message(message),
            ConnEvent::Connecting { host, port, tls } => self.session.edit(|e| {
                e.set_status(net, NetStatus::Connecting { host: host.clone() });
                info(
                    e,
                    LineKind::Info,
                    "connecting",
                    vec![host, port.to_string(), if tls { "tls" } else { "" }.into()],
                );
            }),
            ConnEvent::ConnectFailed { message } => self
                .session
                .edit(|e| info(e, LineKind::Error, "connect-failed", vec![message])),
            ConnEvent::Connected => self
                .session
                .edit(|e| e.set_status(net, NetStatus::LoggingIn)),
            ConnEvent::Registered { .. } => {}
            ConnEvent::NickTaken { taken, trying } => self
                .session
                .edit(|e| info(e, LineKind::Info, "nick-taken", vec![taken, trying])),
            ConnEvent::SaslLoggedIn => self
                .session
                .edit(|e| info(e, LineKind::Info, "sasl-ok", vec![])),
            ConnEvent::SaslFailed { code } => self
                .session
                .edit(|e| info(e, LineKind::Error, "sasl-failed", vec![code.to_string()])),
            ConnEvent::SaslNoPlain => self
                .session
                .edit(|e| info(e, LineKind::Error, "sasl-no-plain", vec![])),
            ConnEvent::Lost { reason, .. } => self.session.edit(|e| {
                let (why, msg) = match reason {
                    LostReason::ClosedByServer => ("closed", String::new()),
                    LostReason::NoAnswer => ("no-answer", String::new()),
                    LostReason::Error { message } => ("error", message),
                };
                info(e, LineKind::Error, "lost", vec![why.into(), msg]);
                self.closed(e);
            }),
            ConnEvent::Closed => self.session.edit(|e| {
                info(e, LineKind::Info, "closed", vec![]);
                self.closed(e);
            }),
            ConnEvent::Reconnecting { seconds } => self.session.edit(|e| {
                info(e, LineKind::Info, "reconnecting", vec![seconds.to_string()]);
                e.set_status(net, NetStatus::WaitingToReconnect);
            }),
            ConnEvent::Trace { .. } => {}
        }
    }

    fn closed(&self, e: &mut Edit) {
        for b in e.buffers_of(self.net) {
            if e.st
                .bufs
                .get(&b)
                .is_some_and(|b| b.kind == BufferKind::Channel && b.joined)
            {
                e.set_joined(b, false);
            }
        }
        e.set_status(self.net, NetStatus::Disconnected);
    }

    fn on_message(&self, m: Message) {
        let isup = self.isupport();
        let net = self.net;
        let cfg = self.cfg();
        let time = time_of(&m);
        let nick = nick_of(&m.prefix).to_string();
        let ss = &self.session;
        let line =
            |kind: LineKind, nick: &str, args: Vec<String>| Line::event(kind, nick, args).at(time);
        // someone ignored: what they say or ask does not come in
        if matches!(
            m.command.as_str(),
            "PRIVMSG" | "NOTICE" | "INVITE" | "TAGMSG"
        ) && crate::ignore::ignored(&cfg.ignore, m.prefix.as_deref().unwrap_or(""), |t| {
            isup.lower(t.to_string())
        }) {
            return;
        }
        match m.command.as_str() {
            "PRIVMSG" | "NOTICE" => self.on_privmsg(&m, &isup, &cfg),
            "JOIN" => {
                let chan = param(&m, 0).to_string();
                let host = userhost_of(&m.prefix);
                let account = if self.caps().contains("extended-join") {
                    Some(param(&m, 1).to_string()).filter(|a| !a.is_empty() && a != "*")
                } else {
                    None
                };
                ss.edit(|e| {
                    let b = e.buffer(net, &chan, BufferKind::Channel);
                    let me = e.net(net).is_some_and(|n| n.is_self(&nick));
                    if me {
                        e.clear_members(b);
                        e.set_joined(b, true);
                        e.add_line(b, line(LineKind::Join, &nick, vec![chan.clone()]).own(true));
                        e.emit(ModelEvent::Joined { buffer: b });
                    } else {
                        let mut mem = Member::new(&nick);
                        mem.host = host.clone();
                        mem.account = account;
                        e.upsert_member(b, mem, true);
                        e.add_line(
                            b,
                            line(LineKind::Join, &nick, vec![host.unwrap_or_default()]),
                        );
                    }
                });
            }
            "PART" => {
                let why = param(&m, 1).to_string();
                ss.edit(|e| {
                    let Some(b) = e.find(net, param(&m, 0)) else {
                        return;
                    };
                    if e.net(net).is_some_and(|n| n.is_self(&nick)) {
                        e.set_joined(b, false);
                        e.add_line(b, line(LineKind::Part, &nick, vec![why]).own(true));
                    } else {
                        e.remove_member(b, &nick);
                        e.add_line(b, line(LineKind::Part, &nick, vec![why]));
                    }
                });
            }
            "QUIT" => {
                let why = param(&m, 0).to_string();
                ss.edit(|e| {
                    let key = isup.lower(nick.clone());
                    for b in e.buffers_of(net) {
                        let query = e.st.bufs.get(&b).is_some_and(|x| {
                            x.kind == BufferKind::Query && isup.lower(x.name.clone()) == key
                        });
                        if e.remove_member(b, &nick) || query {
                            e.add_line(b, line(LineKind::Quit, &nick, vec![why.clone()]));
                        }
                    }
                });
            }
            "KICK" => {
                let (victim, why) = (param(&m, 1).to_string(), param(&m, 2).to_string());
                ss.edit(|e| {
                    let Some(b) = e.find(net, param(&m, 0)) else {
                        return;
                    };
                    let me = e.net(net).is_some_and(|n| n.is_self(&victim));
                    if me {
                        e.set_joined(b, false);
                    } else {
                        e.remove_member(b, &victim);
                    }
                    e.add_line(b, line(LineKind::Kick, &nick, vec![victim, why]).own(me));
                });
            }
            "NICK" => {
                let new = param(&m, 0).to_string();
                ss.edit(|e| {
                    let me = e.net(net).is_some_and(|n| n.is_self(&nick));
                    if me {
                        e.set_own_nick(net, &new);
                    }
                    e.emit(ModelEvent::NickChanged {
                        network: net,
                        old: nick.clone(),
                        new: new.clone(),
                        own: me,
                    });
                    let key = isup.lower(nick.clone());
                    for b in e.buffers_of(net) {
                        let (kind, joined, name) = match e.st.bufs.get(&b) {
                            Some(x) => (x.kind, x.joined, x.name.clone()),
                            None => continue,
                        };
                        let mut hit = e.rename_member(b, &nick, &new);
                        if kind == BufferKind::Query && isup.lower(name) == key {
                            if e.find(net, &new).is_none() {
                                e.rename_buffer(b, &new);
                            }
                            hit = true;
                        }
                        if hit || (me && kind == BufferKind::Channel && joined) {
                            e.add_line(b, line(LineKind::Nick, &nick, vec![new.clone()]).own(me));
                        }
                    }
                    if me {
                        let s = e.server(net);
                        e.add_line(s, line(LineKind::Nick, &nick, vec![new.clone()]).own(true));
                    }
                });
            }
            "TOPIC" => {
                let topic = param(&m, 1).to_string();
                ss.edit(|e| {
                    let b = e.buffer(net, param(&m, 0), BufferKind::Channel);
                    let me = e.net(net).is_some_and(|n| n.is_self(&nick));
                    e.set_topic(b, &topic, Some(&nick));
                    let mut l = line(LineKind::Topic, &nick, vec![topic]).own(me);
                    l.code = "set".into();
                    e.add_line(b, l);
                });
            }
            "MODE" => self.on_mode(&m, &isup, &nick, time),
            "INVITE" => ss.edit(|e| {
                let s = e.server(net);
                e.add_line(
                    s,
                    line(LineKind::Invite, &nick, vec![param(&m, 1).to_string()]),
                );
            }),
            "AWAY" => {
                let away = !m.params.is_empty();
                ss.edit(|e| {
                    for b in e.buffers_of(net) {
                        e.change_member(b, &nick, |mem| {
                            let changed = mem.away != away;
                            mem.away = away;
                            changed
                        });
                    }
                });
            }
            "ACCOUNT" => {
                let acc = Some(param(&m, 0).to_string()).filter(|a| a != "*");
                ss.edit(|e| {
                    for b in e.buffers_of(net) {
                        e.change_member(b, &nick, |mem| {
                            mem.account = acc.clone();
                            false
                        });
                    }
                });
            }
            "CHGHOST" => {
                let host = format!("{}@{}", param(&m, 0), param(&m, 1));
                ss.edit(|e| {
                    for b in e.buffers_of(net) {
                        e.change_member(b, &nick, |mem| {
                            mem.host = Some(host.clone());
                            false
                        });
                    }
                });
            }
            "ERROR" => ss.edit(|e| {
                let s = e.server(net);
                e.add_line(s, Line::new(LineKind::Error, "", param(&m, 0)));
            }),
            c if c.len() == 3 && c.bytes().all(|b| b.is_ascii_digit()) => {
                self.on_numeric(&m, c.parse().unwrap_or(0), &isup, &cfg, time)
            }
            _ => {}
        }
    }

    fn caps(&self) -> HashSet<String> {
        self.connection()
            .map(|c| c.caps().into_iter().collect())
            .unwrap_or_default()
    }

    fn on_privmsg(&self, m: &Message, isup: &ISupport, cfg: &IrcConfig) {
        let notice = m.command == "NOTICE";
        let (target, text) = (param(m, 0).to_string(), param(m, 1).to_string());
        let nick = nick_of(&m.prefix).to_string();
        let time = time_of(m);
        let net = self.net;
        let server_notice = nick.is_empty()
            || (notice
                && nick.contains('.')
                && !m.prefix.as_deref().unwrap_or("").contains('!')
                && !isup.is_channel(target.clone()));
        if server_notice {
            self.session.edit(|e| {
                let s = e.server(net);
                e.add_line(s, Line::new(LineKind::Notice, &nick, &text).at(time));
            });
            return;
        }
        let mut kind = if notice {
            LineKind::Notice
        } else {
            LineKind::Privmsg
        };
        let mut body = text.clone();
        if let Some(ctcp) = text.strip_prefix('\x01') {
            let ctcp = ctcp.trim_end_matches('\x01');
            let (cmd, arg) = ctcp.split_once(' ').unwrap_or((ctcp, ""));
            let cmd = cmd.to_ascii_uppercase();
            if cmd == "ACTION" {
                kind = LineKind::Action;
                body = arg.to_string();
            } else {
                self.session.edit(|e| {
                    let s = e.server(net);
                    let mut l = if notice {
                        Line::coded(LineKind::Ctcp, "reply", vec![ctcp.to_string()])
                    } else {
                        Line::coded(LineKind::Ctcp, "request", vec![cmd.clone()])
                    };
                    l.nick = nick.clone();
                    e.add_line(s, l.at(time));
                });
                if !notice {
                    let reply = match cmd.as_str() {
                        "VERSION" => Some(format!("{} on {}", cfg.version, std::env::consts::OS)),
                        "PING" => Some(arg.to_string()),
                        "TIME" => Some(ctime()),
                        "CLIENTINFO" => Some("ACTION CLIENTINFO PING TIME VERSION".into()),
                        _ => None,
                    };
                    if let Some(r) = reply {
                        let body = if r.is_empty() {
                            format!("\x01{cmd}\x01")
                        } else {
                            format!("\x01{cmd} {r}\x01")
                        };
                        if let Ok(l) = build("NOTICE".into(), vec![nick, body]) {
                            self.send(l);
                        }
                    }
                }
                return;
            }
        }
        let active = self.state().active;
        self.session.edit(|e| {
            let Some(n) = e.net(net) else { return };
            let me = n.is_self(&nick);
            let own_nick = n.nick.clone();
            let chan = target
                .trim_start_matches(|c| isup.prefix_chars().contains(c))
                .to_string();
            let b = if isup.is_channel(chan.clone()) {
                e.buffer(net, &chan, BufferKind::Channel)
            } else if kind == LineKind::Notice && !me {
                // notices from people: their query, or where we are, or the server window
                e.find(net, &nick)
                    .or(active.filter(|a| e.st.bufs.get(a).is_some_and(|b| b.net == net)))
                    .unwrap_or_else(|| e.server(net))
            } else {
                e.buffer(net, if me { &target } else { &nick }, BufferKind::Query)
            };
            let hl = !me && is_highlight(isup, &own_nick, &cfg.highlight_words, &body);
            let mut l = Line::new(kind, &nick, &body).at(time).own(me);
            l.highlight = hl;
            l.tags = m.tags.clone();
            e.add_line(b, l);
        });
    }

    fn on_mode(&self, m: &Message, isup: &ISupport, nick: &str, time: Option<f64>) {
        let net = self.net;
        let target = param(m, 0).to_string();
        let shown: Vec<String> = m.params[1.min(m.params.len())..].to_vec();
        if !isup.is_channel(target.clone()) {
            self.session.edit(|e| {
                let s = e.server(net);
                e.add_line(
                    s,
                    Line::coded(LineKind::Mode, "user", vec![shown.join(" ")]).at(time),
                );
            });
            return;
        }
        let (pm, pc) = (isup.prefix_modes(), isup.prefix_chars());
        let groups = isup.chanmodes();
        let in_group = |i: usize, c: char| groups.get(i).is_some_and(|g| g.contains(c));
        self.session.edit(|e| {
            let Some(b) = e.find(net, &target) else {
                return;
            };
            let mut args = m.params.iter().skip(2);
            let mut sign = '+';
            for c in param(m, 1).chars() {
                if c == '+' || c == '-' {
                    sign = c;
                    continue;
                }
                let takes = pm.contains(c)
                    || in_group(0, c)
                    || in_group(1, c)
                    || (in_group(2, c) && sign == '+');
                let arg = if takes { args.next() } else { None };
                if let (true, Some(who)) = (pm.contains(c), arg) {
                    let p = isup.mode_to_prefix(c.to_string());
                    e.change_member(b, who, |mem| {
                        let new = if sign == '+' {
                            let all = format!("{}{}", mem.prefix, p);
                            pc.chars().filter(|x| all.contains(*x)).collect()
                        } else {
                            mem.prefix.replace(p.as_str(), "")
                        };
                        let changed = new != mem.prefix;
                        mem.prefix = new;
                        changed
                    });
                }
            }
            let who = if nick.is_empty() {
                e.net(net).map(|n| n.name.clone()).unwrap_or_default()
            } else {
                nick.to_string()
            };
            e.add_line(
                b,
                Line::event(LineKind::Mode, &who, vec![shown.join(" ")]).at(time),
            );
        });
    }

    fn on_numeric(&self, m: &Message, n: u16, isup: &ISupport, cfg: &IrcConfig, time: Option<f64>) {
        let net = self.net;
        let p = &m.params;
        let last = p.last().cloned().unwrap_or_default();
        let rest = || p.iter().skip(1).cloned().collect::<Vec<_>>().join(" ");
        let ss = &self.session;
        let server_line = |kind: LineKind, text: String| {
            ss.edit(|e| {
                let s = e.server(net);
                e.add_line(s, Line::new(kind, "", &text).at(time));
            })
        };
        match n {
            1 => {
                let me = param(m, 0).to_string();
                ss.edit(|e| {
                    e.set_own_nick(net, &me);
                    e.set_status(net, NetStatus::Connected);
                    let s = e.server(net);
                    e.add_line(s, Line::new(LineKind::Info, "", &last).at(time));
                    e.emit(ModelEvent::Welcome { network: net });
                });
                self.autojoin(cfg);
            }
            2 | 3 | 250..=255 | 265 | 266 => server_line(LineKind::Info, rest()),
            4 => {}
            5 => {
                if p.len() > 2 {
                    isup.update(p[1..p.len() - 1].to_vec());
                }
                if cfg
                    .name
                    .as_deref()
                    .is_none_or(|x| x.is_empty() || x == cfg.conn.host)
                    && let Some(name) = isup.network()
                {
                    ss.edit(|e| e.set_net_name(net, &name));
                }
            }
            375 | 372 | 376 | 422 => {
                if cfg.show_motd {
                    server_line(LineKind::Motd, last)
                }
            }
            332 => ss.edit(|e| {
                let b = e.buffer(net, param(m, 1), BufferKind::Channel);
                e.set_topic(b, &last, None);
                e.add_line(
                    b,
                    Line::coded(LineKind::Topic, "is", vec![last.clone()]).at(time),
                );
            }),
            333 => ss.edit(|e| {
                if let Some(b) = e.find(net, param(m, 1)) {
                    e.set_topic_by(b, param(m, 2).split('!').next().unwrap_or(""));
                }
            }),
            353 => {
                let chan = param(m, 2).to_string();
                let found = ss.edit(|e| {
                    let Some(b) = e.find(net, &chan) else {
                        return false;
                    };
                    let mut st = self.state();
                    if st.names_pending.insert(b) {
                        e.clear_members(b);
                    }
                    drop(st);
                    for item in param(m, 3).split_whitespace() {
                        let pn = isup.split_prefix(item.to_string());
                        let (nick, host) = match pn.nick.split_once('!') {
                            Some((n, h)) => (n.to_string(), Some(h.to_string())),
                            None => (pn.nick.clone(), None),
                        };
                        let mut mem = Member::new(&nick);
                        mem.prefix = pn.prefix;
                        mem.host = host;
                        e.upsert_member(b, mem, false);
                    }
                    true
                });
                if !found {
                    server_line(LineKind::Info, rest());
                }
            }
            366 => ss.edit(|e| {
                if let Some(b) = e.find(net, param(m, 1)) {
                    self.state().names_pending.remove(&b);
                    e.members_reset(b);
                }
            }),
            311 | 312 | 313 | 317 | 318 | 319 | 330 | 338 | 378 | 671 | 276 | 307 | 320 | 301
            | 314 | 369 => {
                self.gather_whois(n, p, isup);
                let target = self.state().whois_target;
                ss.edit(|e| {
                    let b = target
                        .filter(|t| e.st.bufs.contains_key(t))
                        .unwrap_or_else(|| e.server(net));
                    e.add_line(
                        b,
                        Line::coded(
                            LineKind::Whois,
                            &n.to_string(),
                            p[1.min(p.len())..].to_vec(),
                        )
                        .at(time),
                    );
                });
                if n == 318 || n == 369 {
                    self.state().whois_target = None;
                }
            }
            302 => {
                let wanted = !self.state().host_lookups.is_empty();
                if wanted {
                    for item in last.split_whitespace() {
                        let (nick, uh) = item.split_once('=').unwrap_or((item, ""));
                        let nick = nick.trim_end_matches('*');
                        let key = isup.lower(nick.to_string());
                        if self.state().host_lookups.remove(&key) && uh.len() > 1 {
                            self.set_host(nick, &uh[1..]);
                        }
                    }
                } else {
                    server_line(LineKind::Info, rest());
                }
            }
            367 if p.len() > 2 => {
                let b = ss.read(|s| {
                    s.nets
                        .get(&net)
                        .and_then(|x| x.buffers.get(&x.lower(&p[1])).copied())
                });
                match b {
                    Some(b) => self.state().bans_pending.entry(b).or_default().push(Ban {
                        mask: p[2].clone(),
                        set_by: p.get(3).cloned().unwrap_or_default(),
                        time: p.get(4).and_then(|t| t.parse().ok()),
                    }),
                    None => server_line(LineKind::Info, rest()),
                }
            }
            321 if self.state().channels_pending.is_some() => {}
            322 if self.state().channels_pending.is_some() => {
                let info = ChannelInfo {
                    name: param(m, 1).to_string(),
                    users: param(m, 2).parse().unwrap_or(0),
                    topic: crate::format::strip(p.get(3).cloned().unwrap_or_default()),
                };
                if let Some(l) = self.state().channels_pending.as_mut()
                    && l.len() < MAX_CHANNELS
                {
                    l.push(info);
                }
            }
            323 if self.state().channels_pending.is_some() => {
                let mut channels = self.state().channels_pending.take().unwrap_or_default();
                channels.sort_by(|a, b| b.users.cmp(&a.users).then(a.name.cmp(&b.name)));
                ss.edit(|e| {
                    e.emit(ModelEvent::Channels {
                        network: net,
                        channels,
                    })
                });
            }
            368 => {
                let b = ss.read(|s| {
                    s.nets
                        .get(&net)
                        .and_then(|x| x.buffers.get(&x.lower(param(m, 1))).copied())
                });
                if let Some(b) = b {
                    let bans = self.state().bans_pending.remove(&b).unwrap_or_default();
                    ss.edit(|e| e.emit(ModelEvent::Bans { buffer: b, bans }));
                }
            }
            324 => ss.edit(|e| {
                let b = e.find(net, param(m, 1)).unwrap_or_else(|| e.server(net));
                e.add_line(
                    b,
                    Line::coded(
                        LineKind::Mode,
                        "channel",
                        vec![p[2.min(p.len())..].join(" ")],
                    )
                    .at(time),
                );
            }),
            329 => {}
            900 | 305 | 306 => server_line(LineKind::Info, last),
            401 | 406
                if p.len() > 1 && self.state().whois.contains_key(&isup.lower(p[1].clone())) =>
            {
                self.state().whois.remove(&isup.lower(p[1].clone()));
                ss.edit(|e| {
                    e.emit(ModelEvent::Whois {
                        network: net,
                        info: WhoisInfo {
                            nick: p[1].clone(),
                            error: true,
                            ..WhoisInfo::default()
                        },
                    });
                    let s = e.server(net);
                    e.add_line(s, Line::new(LineKind::Error, "", &rest()).at(time));
                });
            }
            401 | 403 | 404 | 405 | 406 | 471 | 473 | 474 | 475 | 477 | 482 | 442 | 443 | 441
            | 461 | 421 | 433 | 432 => ss.edit(|e| {
                let b = if p.len() > 2 {
                    e.find(net, &p[1])
                } else {
                    None
                }
                .unwrap_or_else(|| e.server(net));
                e.add_line(b, Line::new(LineKind::Error, "", &rest()).at(time));
            }),
            _ => server_line(LineKind::Info, rest()),
        }
    }

    fn autojoin(&self, cfg: &IrcConfig) {
        let isup = self.isupport();
        let mut seen = HashSet::new();
        let open: Vec<String> = self.session.read(|s| {
            s.nets
                .get(&self.net)
                .map(|n| {
                    n.buffers
                        .values()
                        .filter_map(|b| s.bufs.get(b))
                        .filter(|b| b.kind == BufferKind::Channel)
                        .map(|b| b.name.clone())
                        .collect()
                })
                .unwrap_or_default()
        });
        let keys = self.state().channel_keys.clone();
        for c in cfg.autojoin.iter().cloned().chain(open) {
            let mut parts = c.split_whitespace();
            let Some(name) = parts.next() else { continue };
            let low = isup.lower(name.to_string());
            if !seen.insert(low.clone()) {
                continue;
            }
            let key = parts
                .next()
                .map(String::from)
                .or_else(|| keys.get(&low).cloned());
            let mut params = vec![name.to_string()];
            params.extend(key);
            if let Ok(l) = build("JOIN".into(), params) {
                self.send(l);
            }
        }
    }

    fn set_host(&self, nick: &str, host: &str) {
        if !host.contains('@') {
            return;
        }
        let net = self.net;
        self.session.edit(|e| {
            for b in e.buffers_of(net) {
                e.change_member(b, nick, |mem| {
                    mem.host = Some(host.to_string());
                    false
                });
            }
            e.emit(ModelEvent::UserHost {
                network: net,
                nick: nick.to_string(),
                host: host.to_string(),
            });
        });
    }

    fn gather_whois(&self, n: u16, p: &[String], isup: &ISupport) {
        if p.len() < 2 {
            return;
        }
        let key = isup.lower(p[1].clone());
        let last = p.last().cloned().unwrap_or_default();
        let mut st = self.state();
        let w = st.whois.entry(key.clone()).or_insert_with(|| WhoisInfo {
            nick: p[1].clone(),
            ..WhoisInfo::default()
        });
        match n {
            311 | 314 if p.len() > 5 => {
                w.ident = Some(p[2].clone());
                w.hostname = Some(p[3].clone());
                w.real_name = Some(last);
                w.whowas = n == 314;
            }
            312 if p.len() > 2 => {
                w.server = Some(p[2].clone());
                w.server_info = Some(last);
            }
            313 => w.operator = Some(last),
            317 if p.len() > 2 => {
                w.idle = p[2].parse().ok();
                w.logon = p.get(3).and_then(|x| x.parse().ok());
            }
            319 => {
                let c = w.channels.take().unwrap_or_default();
                w.channels = Some(format!("{c} {last}").trim().to_string());
            }
            330 if p.len() > 2 => w.account = Some(p[2].clone()),
            671 => w.secure = true,
            301 => w.away = Some(last),
            338 | 378 => w.actual_host = Some(p[2.min(p.len())..].join(" ")),
            318 | 369 => {
                let info = st.whois.remove(&key);
                drop(st);
                if let Some(info) =
                    info.filter(|i| i.ident.is_some() || i.server.is_some() || i.account.is_some())
                {
                    if let (Some(u), Some(h)) = (&info.ident, &info.hostname) {
                        self.set_host(&info.nick, &format!("{u}@{h}"));
                    }
                    self.session.edit(|e| {
                        e.emit(ModelEvent::Whois {
                            network: self.net,
                            info,
                        })
                    });
                }
            }
            _ => {}
        }
    }
}

fn ctime() -> String {
    // "Sat Dec 19 10:00:00 2026", in UTC (the core keeps no time zone)
    let secs = crate::model::now() as i64;
    let days = secs.div_euclid(86400);
    let (h, mi, s) = (
        secs.rem_euclid(86400) / 3600,
        secs.rem_euclid(3600) / 60,
        secs.rem_euclid(60),
    );
    let wd = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"][days.rem_euclid(7) as usize];
    // civil from days (Howard Hinnant)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(mo <= 2);
    let mon = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ][(mo - 1) as usize];
    format!("{wd} {mon} {d:2} {h:02}:{mi:02}:{s:02} {y} UTC")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlights() {
        let i = ISupport::new();
        let w = vec!["balloon".to_string()];
        assert!(is_highlight(&i, "Bas", &w, "hey bas, hi"));
        assert!(is_highlight(&i, "Bas", &w, "\x02bas\x02: look"));
        assert!(!is_highlight(&i, "Bas", &w, "basket"));
        assert!(!is_highlight(&i, "Bas", &w, "bas_ is away"));
        assert!(is_highlight(&i, "Bas", &w, "the balloon!"));
        assert!(is_highlight(&i, "[bas]", &[], "hi [BAS]"));
        assert!(!is_highlight(&i, "", &w, "hi"));
    }

    #[test]
    fn the_time() {
        let t = ctime();
        assert_eq!(t.len(), 28, "{t}");
        assert!(t.ends_with(" UTC"));
    }
}
