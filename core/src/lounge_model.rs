//! A The Lounge account in the model: its networks, channels, queries, members and lines,
//! from The Lounge's Socket.IO events ("init", "msg", "more", "join", "names", ...).
//!
//! The account-level things (logging in, the token, uploads) reach the app as
//! [`LoungeEvent`]s, as from a bare [`LoungeConnection`]; everything about networks and
//! channels goes into the [`Session`].

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::commands::{self, Input};
use crate::conn::runtime;
use crate::http::{self, UploadListener, UploadResult};
use crate::lounge::{LoungeConfig, LoungeConnection, LoungeEvent, LoungeListener};
use crate::model::{
    Ban, BufferKind, Edit, Line, LineKind, Member, ModelEvent, NetStatus, Session, WhoisInfo,
};
use crate::proto::ISupport;

#[derive(Default)]
struct State {
    /// The Lounge's network uuid -> our network
    nets: HashMap<String, u64>,
    /// The Lounge's channel id -> our buffer
    chans: HashMap<i64, u64>,
    /// buffer -> The Lounge's channel id
    ids: HashMap<u64, i64>,
    /// network -> its lobby's channel id (the server window)
    lobby: HashMap<u64, i64>,
    /// network -> connected to IRC (The Lounge's side)
    online: HashMap<u64, bool>,
    /// the newest message id seen per buffer (The Lounge resends some)
    last: HashMap<u64, i64>,
    /// live messages that came while a buffer's history loads
    pending: HashMap<u64, Vec<Value>>,
    /// the oldest message id shown per buffer: older messages are asked for before it
    oldest: HashMap<u64, i64>,
    /// buffers asking for older messages now, and those whose start is shown
    paginating: HashSet<u64>,
    at_start: HashSet<u64>,
    /// WHOIS asked for, by lower-case nick: (quietly, when)
    whois: HashMap<String, (bool, Instant)>,
    /// queries The Lounge opened only to show a WHOIS in: closed again
    whois_windows: HashSet<i64>,
    /// The Lounge takes uploads (its "configuration"), up to this many bytes (0: any size)
    upload_ok: bool,
    upload_max: u64,
    /// files waiting for an upload token, oldest first
    uploads: Vec<Upload>,
    next_upload: u64,
}

struct Upload {
    id: u64,
    name: String,
    content_type: String,
    data: Vec<u8>,
    listener: Arc<dyn UploadListener>,
}

struct Inner {
    session: Arc<Session>,
    app: Arc<dyn LoungeListener>,
    state: Mutex<State>,
    conn: Mutex<Option<Arc<LoungeConnection>>>,
}

/// A The Lounge account with its networks in the session.
#[derive(uniffi::Object)]
pub struct LoungeAccount {
    inner: Arc<Inner>,
}

struct Listener(Weak<Inner>);

impl LoungeListener for Listener {
    fn on_event(&self, event: LoungeEvent) {
        let Some(inner) = self.0.upgrade() else {
            return;
        };
        match event {
            LoungeEvent::Event { name, data } => {
                let d: Value = data
                    .as_deref()
                    .and_then(|d| serde_json::from_str(d).ok())
                    .unwrap_or(Value::Null);
                if !inner.on_event(&name, &d) {
                    inner.app.on_event(LoungeEvent::Event { name, data });
                }
            }
            LoungeEvent::Lost { .. } | LoungeEvent::Closed => {
                inner.offline();
                inner.app.on_event(event);
            }
            e => inner.app.on_event(e),
        }
    }
}

fn s(v: &Value, k: &str) -> String {
    match v.get(k) {
        Some(Value::String(x)) => x.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn int(v: &Value, k: &str) -> Option<i64> {
    v.get(k)
        .and_then(|x| x.as_i64().or_else(|| x.as_f64().map(|f| f as i64)))
}

/// "2026-12-19T10:00:00.000Z" -> unix seconds
fn parse_time(v: &Value) -> Option<f64> {
    v.get("time")
        .and_then(Value::as_str)
        .and_then(|t| crate::proto::server_time(t.to_string()))
}

#[uniffi::export]
impl LoungeAccount {
    /// listener hears about the account itself (logging in, the token, uploads, other events).
    #[uniffi::constructor]
    pub fn new(
        session: Arc<Session>,
        config: LoungeConfig,
        listener: Arc<dyn LoungeListener>,
    ) -> Arc<Self> {
        let inner = Arc::new(Inner {
            session,
            app: listener,
            state: Mutex::new(State::default()),
            conn: Mutex::new(None),
        });
        let conn = LoungeConnection::new(config, Arc::new(Listener(Arc::downgrade(&inner))));
        *inner.conn.lock().unwrap_or_else(|e| e.into_inner()) = Some(conn);
        Arc::new(LoungeAccount { inner })
    }

    pub fn connect(&self) {
        if let Some(c) = self.inner.conn() {
            c.connect();
        }
    }

    pub fn disconnect(&self, reconnect: bool) {
        if let Some(c) = self.inner.conn() {
            c.disconnect(reconnect);
        }
    }

    /// Take the account's networks out of the session (after disconnect()).
    pub fn remove(&self) {
        self.disconnect(false);
        let nets: Vec<u64> = self.inner.state().nets.values().copied().collect();
        self.inner.session.edit(|e| {
            for n in nets {
                e.remove_network(n);
            }
        });
    }

    pub fn set_config(&self, config: LoungeConfig) {
        if let Some(c) = self.inner.conn() {
            c.set_config(config);
        }
    }

    pub fn is_connected(&self) -> bool {
        self.inner.conn().is_some_and(|c| c.is_connected())
    }

    /// The Lounge takes uploads now (it said so, and we are logged in).
    pub fn takes_uploads(&self) -> bool {
        self.is_logged_in() && self.inner.state().upload_ok
    }

    /// Upload a file through The Lounge's own uploader; listener hears once.
    pub fn upload(
        &self,
        name: String,
        content_type: String,
        data: Vec<u8>,
        listener: Arc<dyn UploadListener>,
    ) {
        let mut st = self.inner.state();
        if !st.upload_ok || !self.is_logged_in() {
            drop(st);
            return listener.on_upload(UploadResult::NotNow);
        }
        if st.upload_max > 0 && data.len() as u64 > st.upload_max {
            let max = st.upload_max;
            drop(st);
            return listener.on_upload(UploadResult::TooLarge { max });
        }
        // one token per file, asked for now; no token in 20 seconds: no answer
        st.next_upload += 1;
        let id = st.next_upload;
        st.uploads.push(Upload {
            id,
            name,
            content_type,
            data,
            listener,
        });
        drop(st);
        self.inner.emit("upload:auth", Value::Null);
        let inner = Arc::downgrade(&self.inner);
        runtime().spawn(async move {
            tokio::time::sleep(Duration::from_secs(20)).await;
            let Some(inner) = inner.upgrade() else { return };
            let mut st = inner.state();
            if let Some(i) = st.uploads.iter().position(|u| u.id == id) {
                let u = st.uploads.remove(i);
                drop(st);
                u.listener.on_upload(UploadResult::NoAnswer);
            }
        });
    }

    pub fn is_logged_in(&self) -> bool {
        self.inner.conn().is_some_and(|c| c.is_logged_in())
    }

    /// A Socket.IO event of the app's own (data is JSON); false if it is not valid JSON.
    pub fn emit(&self, name: String, data: Option<String>) -> bool {
        self.inner.conn().is_some_and(|c| c.emit(name, data))
    }

    /// The account's networks.
    pub fn networks(&self) -> Vec<u64> {
        let mut v: Vec<u64> = self.inner.state().nets.values().copied().collect();
        v.sort();
        v
    }

    /// Whether the network is connected to IRC (on The Lounge's side).
    pub fn is_online(&self, network: u64) -> bool {
        self.inner
            .state()
            .online
            .get(&network)
            .copied()
            .unwrap_or(false)
    }

    /// A line typed in buffer: The Lounge carries out its commands itself; a few are ours.
    pub fn input(&self, buffer: u64, text: String) -> Input {
        let inner = &self.inner;
        let Some(target) = inner.target(buffer) else {
            return Input::Done;
        };
        let mut text = text;
        if let Some((cmd, rest)) = commands::split(&text) {
            let args: Vec<&str> = rest.split_whitespace().collect();
            let info = inner.session.buffer(buffer);
            let channel = info.as_ref().is_some_and(|b| b.kind == BufferKind::Channel);
            match cmd.as_str() {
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
                "banlist" | "bans" if channel => return Input::Bans { buffer },
                "whois" | "wi" if !args.is_empty() => {
                    let nick = args[args.len() - 1].to_string();
                    inner
                        .state()
                        .whois
                        .insert(nick.to_lowercase(), (false, Instant::now()));
                    inner.emit("input", json!({"target": target, "text": text}));
                    return Input::Whois { nick };
                }
                "op" | "deop" | "voice" | "devoice" if channel && rest.contains(['*', '?']) => {
                    // The Lounge knows no wildcards: name the people
                    let net = info.as_ref().map(|b| b.network).unwrap_or(0);
                    let own = inner
                        .session
                        .read(|s| s.nets.get(&net).map(|n| n.nick.clone()))
                        .unwrap_or_default();
                    let isup = inner.session.isupport(net).unwrap_or_default();
                    let mode = if cmd.ends_with("op") { 'o' } else { 'v' };
                    let members = inner.session.members(buffer);
                    let nicks = commands::expand_nicks(
                        &members,
                        &isup,
                        &own,
                        &args,
                        mode,
                        !cmd.starts_with("de"),
                    );
                    if nicks.is_empty() {
                        inner.session.edit(|e| {
                            e.add_line(
                                buffer,
                                Line::coded(LineKind::Info, "no-one-for-mode", vec![]),
                            )
                        });
                        return Input::Done;
                    }
                    text = format!("/{cmd} {}", nicks.join(" "));
                }
                _ => {}
            }
        }
        // "//x" goes as it is: The Lounge reads it as the message "/x" itself
        inner.emit("input", json!({"target": target, "text": text}));
        Input::Done
    }

    /// Say text in buffer as a message, also when it starts with "/"; action: /me.
    pub fn say(&self, buffer: u64, text: String, action: bool) {
        let text = text.replace('\n', " ");
        let line = if action {
            format!("/me {text}")
        } else if text.starts_with('/') {
            format!("/{text}")
        } else {
            text
        };
        if let Some(target) = self.inner.target(buffer) {
            self.inner
                .emit("input", json!({"target": target, "text": line}));
        }
    }

    /// Older messages in buffer, before what is there (as far as The Lounge keeps them): one
    /// request at a time, and none once the start is reached.
    pub fn more(&self, buffer: u64) {
        let inner = &self.inner;
        let id = {
            let mut st = inner.state();
            let Some(id) = st.ids.get(&buffer).copied() else {
                return;
            };
            if inner.conn().is_none_or(|c| !c.is_logged_in()) {
                return;
            }
            // the first history is still coming: that is the start
            if st.pending.contains_key(&buffer) || st.at_start.contains(&buffer) {
                return;
            }
            let Some(&oldest) = st.oldest.get(&buffer) else {
                return;
            };
            if !st.paginating.insert(buffer) {
                return;
            }
            (id, oldest)
        };
        inner.emit(
            "more",
            json!({"target": id.0, "lastId": id.1, "condensed": false}),
        );
    }

    /// The user looks at buffer: The Lounge marks it read (and we refresh a channel's members).
    pub fn open(&self, buffer: u64) {
        let inner = &self.inner;
        let Some(id) = inner.state().ids.get(&buffer).copied() else {
            return;
        };
        if !self.is_logged_in() {
            return;
        }
        inner.emit("open", json!(id));
        if inner
            .session
            .buffer(buffer)
            .is_some_and(|b| b.kind == BufferKind::Channel)
        {
            inner.emit("names", json!({"target": id}));
        }
    }

    /// Mute or unmute buffer (The Lounge keeps it, and its web page shows it too).
    pub fn set_muted(&self, buffer: u64, muted: bool) {
        let inner = &self.inner;
        let Some(id) = inner.state().ids.get(&buffer).copied() else {
            return;
        };
        inner
            .session
            .edit(|e| e.set_counts(buffer, Some(muted), None, None));
        inner.emit("mute", json!({"target": id, "setMutedTo": muted}));
    }

    /// Find out nick's user@host: a WHOIS whose answer is kept out of sight; a UserHost event.
    pub fn lookup_host(&self, network: u64, nick: String) {
        let inner = &self.inner;
        inner
            .state()
            .whois
            .insert(nick.to_lowercase(), (true, Instant::now()));
        let lobby = inner.state().lobby.get(&network).copied();
        if let Some(l) = lobby {
            inner.emit(
                "input",
                json!({"target": l, "text": format!("/whois {nick}")}),
            );
        }
    }

    /// Ask for a channel's ban list; a Bans event.
    pub fn request_bans(&self, buffer: u64) {
        if let Some(t) = self.inner.target(buffer) {
            self.inner
                .emit("input", json!({"target": t, "text": "/banlist"}));
        }
    }

    /// Leave and forget a buffer (The Lounge's /close).
    pub fn close(&self, buffer: u64) {
        if let Some(t) = self.inner.target(buffer) {
            self.inner
                .emit("input", json!({"target": t, "text": "/close"}));
        }
    }
}

impl Inner {
    fn conn(&self) -> Option<Arc<LoungeConnection>> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn emit(&self, name: &str, data: Value) {
        if let Some(c) = self.conn() {
            c.emit(name.to_string(), Some(data.to_string()));
        }
    }
    /// The Lounge's channel id for a buffer (the lobby for a server window).
    fn target(&self, buffer: u64) -> Option<i64> {
        self.state().ids.get(&buffer).copied()
    }
    fn buf(&self, id: &Value) -> Option<u64> {
        id.as_i64()
            .and_then(|i| self.state().chans.get(&i).copied())
    }

    /// The connection to The Lounge went: its networks are out of reach.
    fn offline(&self) {
        let nets: Vec<u64> = {
            let mut st = self.state();
            st.pending.clear(); // the history asked for will not come
            st.online.clear();
            st.nets.values().copied().collect()
        };
        self.session.edit(|e| {
            for n in nets {
                e.set_status(n, NetStatus::Disconnected);
            }
        });
    }

    /// The model's part of an event; false: not ours (the app gets it).
    fn on_event(&self, name: &str, d: &Value) -> bool {
        match name {
            "configuration" => {
                let mut st = self.state();
                st.upload_ok = d["fileUpload"].as_bool().unwrap_or(false);
                st.upload_max = d["fileUploadMaxFileSize"]
                    .as_f64()
                    .filter(|m| *m > 0.0 && m.is_finite())
                    .map_or(0, |m| m as u64);
            }
            "upload:auth" => {
                let Some(token) = d.as_str().map(str::to_string) else {
                    return true;
                };
                let mut st = self.state();
                if st.uploads.is_empty() {
                    return true;
                }
                let u = st.uploads.remove(0);
                drop(st);
                let Some(cfg) = self.conn().map(|c| c.config()) else {
                    return true;
                };
                let Some(base) = http::lounge_base(&cfg.url) else {
                    u.listener.on_upload(UploadResult::Failed {
                        status: 0,
                        message: String::new(),
                    });
                    return true;
                };
                runtime().spawn(async move {
                    let r = http::lounge_post(
                        base,
                        cfg.verify_tls,
                        &token,
                        u.name,
                        u.content_type,
                        u.data,
                    )
                    .await;
                    u.listener.on_upload(r);
                });
            }
            "init" => self.on_init(d),
            "msg" => {
                let Some(b) = self.buf(&d["chan"]) else {
                    return true;
                };
                let m = &d["msg"];
                let text = s(m, "text");
                if text.starts_with("Banlist") && text.ends_with("empty") {
                    self.session.edit(|e| {
                        e.emit(ModelEvent::Bans {
                            buffer: b,
                            bans: Vec::new(),
                        })
                    });
                    return true;
                }
                let mut st = self.state();
                if let Some(p) = st.pending.get_mut(&b) {
                    p.push(m.clone());
                    return true;
                }
                drop(st);
                self.session.edit(|e| self.show(e, b, m, false));
            }
            "more" => {
                let Some(b) = self.buf(&d["chan"]) else {
                    return true;
                };
                let messages = d["messages"].as_array().cloned().unwrap_or_default();
                // older messages, asked for with more(): put in their place
                if self.state().paginating.remove(&b) {
                    if messages.is_empty() {
                        self.state().at_start.insert(b);
                        return true;
                    }
                    // The Lounge sends up to 100 at a time, as its web page asks: fewer is the
                    // start of what it keeps
                    if messages.len() < 100 {
                        self.state().at_start.insert(b);
                    }
                    // only what is older than what was shown before (they come oldest first)
                    let before = self.state().oldest.get(&b).copied().unwrap_or(i64::MAX);
                    self.session.edit(|e| {
                        for m in &messages {
                            self.show_older(e, b, m, before);
                        }
                        e.emit(ModelEvent::Rewritten { buffer: b });
                    });
                    return true;
                }
                let pending = self.state().pending.remove(&b).unwrap_or_default();
                self.session.edit(|e| {
                    e.emit(ModelEvent::HistoryBegin { buffer: b });
                    for m in d["messages"].as_array().into_iter().flatten() {
                        self.show(e, b, m, true);
                    }
                    for m in &pending {
                        self.show(e, b, m, false);
                    }
                    e.emit(ModelEvent::HistoryEnd { buffer: b });
                });
            }
            "join" => {
                let Some(net) = self.state().nets.get(&s(d, "network")).copied() else {
                    return true;
                };
                let ch = &d["chan"];
                if s(ch, "type") == "special" {
                    self.special_list(net, ch);
                    return true;
                }
                let b = self.session.edit(|e| self.add_channel(e, net, ch, false));
                if let Some(b) = b {
                    let name = s(ch, "name").to_lowercase();
                    let asked = s(ch, "type") == "query" && {
                        let st = self.state();
                        st.whois
                            .get(&name)
                            .is_some_and(|(_, t)| t.elapsed() < Duration::from_secs(15))
                    };
                    if asked {
                        if let Some(id) = int(ch, "id") {
                            self.state().whois_windows.insert(id);
                        }
                    } else if d["shouldOpen"].as_bool() == Some(true) {
                        self.session
                            .edit(|e| e.emit(ModelEvent::WantOpen { buffer: b }));
                    }
                }
            }
            "part" => {
                let id = int(d, "chan");
                let b = id.and_then(|i| self.state().chans.remove(&i));
                if let Some(b) = b {
                    self.state().ids.remove(&b);
                    self.session.edit(|e| e.remove_buffer(b));
                }
            }
            "quit" => {
                let net = self.state().nets.remove(&s(d, "network"));
                if let Some(net) = net {
                    // the model first, then our state: always in that order (as edits do)
                    let gone: Vec<u64> = self.session.read(|m| {
                        m.nets
                            .get(&net)
                            .map(|n| n.buffers.values().copied().chain([n.server]).collect())
                            .unwrap_or_default()
                    });
                    let mut st = self.state();
                    for b in gone {
                        if let Some(id) = st.ids.remove(&b) {
                            st.chans.remove(&id);
                        }
                    }
                    drop(st);
                    self.session.edit(|e| e.remove_network(net));
                }
            }
            "network" => {
                for n in d["networks"].as_array().into_iter().flatten() {
                    self.add_network(n, false);
                }
            }
            "nick" => {
                let Some(net) = self.state().nets.get(&s(d, "network")).copied() else {
                    return true;
                };
                let new = s(d, "nick");
                self.session.edit(|e| {
                    let old = e.net(net).map(|n| n.nick.clone()).unwrap_or_default();
                    e.set_own_nick(net, &new);
                    if !old.is_empty() && old != new {
                        e.emit(ModelEvent::NickChanged {
                            network: net,
                            old,
                            new: new.clone(),
                            own: true,
                        });
                    }
                });
            }
            "mute" => {
                if let Some(b) = self.buf(&d["target"]) {
                    let muted = d["status"].as_bool().unwrap_or(false);
                    self.session
                        .edit(|e| e.set_counts(b, Some(muted), muted.then_some(0), None));
                }
            }
            "topic" => {
                if let Some(b) = self.buf(&d["chan"]) {
                    self.session.edit(|e| e.set_topic(b, &s(d, "topic"), None));
                }
            }
            "names" => {
                if let Some(b) = self.buf(&d["id"]) {
                    self.session.edit(|e| {
                        e.clear_members(b);
                        for u in d["users"].as_array().into_iter().flatten() {
                            let nick = s(u, "nick");
                            if nick.is_empty() {
                                continue;
                            }
                            let modes = u.get("modes").or_else(|| u.get("mode"));
                            let prefix = match modes {
                                Some(Value::Array(a)) => {
                                    a.iter().filter_map(Value::as_str).collect()
                                }
                                Some(Value::String(x)) => x.clone(),
                                _ => String::new(),
                            };
                            let mut m = Member::new(&nick);
                            m.prefix = prefix;
                            m.away = u["away"].as_bool().unwrap_or(false)
                                || u["away"].as_str().is_some_and(|a| !a.is_empty());
                            e.upsert_member(b, m, false);
                        }
                        e.members_reset(b);
                    });
                }
            }
            "users" => {
                // the members changed: ask for them anew
                if let Some(b) = self.buf(&d["chan"])
                    && self
                        .session
                        .buffer(b)
                        .is_some_and(|x| x.kind == BufferKind::Channel)
                {
                    self.emit("names", json!({"target": d["chan"]}));
                }
            }
            "channel:state" => {
                if let Some(b) = self.buf(&d["chan"]) {
                    let joined = int(d, "state") == Some(1);
                    self.session.edit(|e| e.set_joined(b, joined));
                }
            }
            "network:status" => {
                let Some(net) = self.state().nets.get(&s(d, "network")).copied() else {
                    return true;
                };
                let on = d["connected"].as_bool().unwrap_or(false);
                self.state().online.insert(net, on);
                self.session.edit(|e| {
                    e.set_status(
                        net,
                        if on {
                            NetStatus::Connected
                        } else {
                            NetStatus::Offline
                        },
                    )
                });
            }
            "network:name" => {
                let Some(net) = self.state().nets.get(&s(d, "uuid")).copied() else {
                    return true;
                };
                self.session.edit(|e| e.set_net_name(net, &s(d, "name")));
            }
            _ => return false,
        }
        true
    }

    fn on_init(&self, d: &Value) {
        let nets = d["networks"].as_array().cloned().unwrap_or_default();
        let uuids: HashSet<String> = nets.iter().map(|n| s(n, "uuid")).collect();
        let ids: HashSet<i64> = nets
            .iter()
            .flat_map(|n| n["channels"].as_array().cloned().unwrap_or_default())
            .filter_map(|c| int(&c, "id"))
            .collect();
        // what The Lounge no longer has
        let (gone_bufs, gone_nets) = {
            let mut st = self.state();
            let gb: Vec<(i64, u64)> = st
                .chans
                .iter()
                .filter(|(i, _)| !ids.contains(i))
                .map(|(i, b)| (*i, *b))
                .collect();
            for (i, b) in &gb {
                st.chans.remove(i);
                st.ids.remove(b);
            }
            let gn: Vec<String> = st
                .nets
                .keys()
                .filter(|u| !uuids.contains(*u))
                .cloned()
                .collect();
            let gn: Vec<u64> = gn.iter().filter_map(|u| st.nets.remove(u)).collect();
            (gb, gn)
        };
        self.session.edit(|e| {
            for (_, b) in gone_bufs {
                e.remove_buffer(b);
            }
            for n in gone_nets {
                e.remove_network(n);
            }
        });
        for n in &nets {
            self.add_network(n, true);
        }
    }

    fn add_network(&self, n: &Value, history: bool) {
        let uuid = s(n, "uuid");
        let name = Some(s(n, "name"))
            .filter(|x| !x.is_empty())
            .unwrap_or_else(|| "network".into());
        let nick = s(n, "nick");
        let existing = self.state().nets.get(&uuid).copied();
        let net = match existing {
            Some(net) => {
                self.session.edit(|e| {
                    e.set_net_name(net, &name);
                    if !nick.is_empty() {
                        e.set_own_nick(net, &nick);
                    }
                });
                net
            }
            None => {
                let net = self
                    .session
                    .edit(|e| e.add_network(&name, &nick, ISupport::new()));
                self.state().nets.insert(uuid, net);
                net
            }
        };
        if let Some(isup) = self.session.isupport(net) {
            server_options(&isup, &n["serverOptions"]);
        }
        let online = n["status"]["connected"].as_bool().unwrap_or(true);
        self.state().online.insert(net, online);
        self.session.edit(|e| {
            e.set_status(
                net,
                if online {
                    NetStatus::Connected
                } else {
                    NetStatus::Offline
                },
            );
            for ch in n["channels"].as_array().into_iter().flatten() {
                self.add_channel(e, net, ch, history);
            }
        });
    }

    fn add_channel(&self, e: &mut Edit, net: u64, ch: &Value, history: bool) -> Option<u64> {
        let id = int(ch, "id")?;
        let typ = s(ch, "type");
        if typ == "special" {
            return None;
        }
        let known = self.state().chans.get(&id).copied();
        let b = match known {
            Some(b) => b,
            None => {
                let b = match typ.as_str() {
                    "lobby" => e.server(net),
                    "query" => e.buffer(net, &s(ch, "name"), BufferKind::Query),
                    _ => e.buffer(net, &s(ch, "name"), BufferKind::Channel),
                };
                let mut st = self.state();
                st.chans.insert(id, b);
                st.ids.insert(b, id);
                if typ == "lobby" {
                    st.lobby.insert(net, id);
                }
                b
            }
        };
        let new = known.is_none();
        e.set_joined(b, typ != "channel" || int(ch, "state") == Some(1));
        e.set_topic(b, &s(ch, "topic"), None);
        let muted = ch["muted"].as_bool();
        if new {
            let unread = int(ch, "unread").map(|u| u.max(0) as u32);
            let hl = int(ch, "highlight").map(|u| u.max(0) as u32);
            e.set_counts(b, muted, unread, hl);
            if typ == "channel" {
                self.emit("names", json!({"target": id}));
            }
        } else if muted.is_some() {
            e.set_counts(b, muted, None, None);
        }
        if new && history {
            self.state().pending.insert(b, Vec::new());
            self.emit(
                "more",
                json!({"target": id, "lastId": -1, "condensed": false}),
            );
        } else {
            for m in ch["messages"].as_array().into_iter().flatten() {
                self.show(e, b, m, true);
            }
        }
        Some(b)
    }

    /// The Lounge answers /banlist with a list window "Banlist for #channel": the bans go to the
    /// channel's ban list, and the window is closed again.
    fn special_list(&self, net: u64, ch: &Value) {
        if s(ch, "special") == "list_bans"
            && let Some(list) = ch["data"].as_array()
        {
            let name = s(ch, "name");
            let chan = name.rsplit(' ').next().unwrap_or("").to_string();
            let bans: Vec<Ban> = list
                .iter()
                .map(|x| Ban {
                    mask: s(x, "hostmask"),
                    set_by: s(x, "banned_by"),
                    time: int(x, "banned_at").map(|t| t / 1000),
                })
                .collect();
            self.session.edit(|e| {
                if let Some(b) = e.find(net, &chan) {
                    e.emit(ModelEvent::Bans { buffer: b, bans });
                }
            });
        }
        if let Some(id) = int(ch, "id") {
            self.emit("input", json!({"target": id, "text": "/close"}));
        }
    }

    /// One of The Lounge's messages, into buffer b.
    fn show(&self, e: &mut Edit, b: u64, m: &Value, history: bool) {
        if let Some(mid) = int(m, "id").filter(|i| *i >= 0) {
            let mut st = self.state();
            let last = st.last.entry(b).or_insert(-1);
            if mid <= *last {
                return;
            }
            *last = mid;
            let oldest = st.oldest.entry(b).or_insert(mid);
            *oldest = (*oldest).min(mid);
            drop(st);
            if let Some(c) = self.conn() {
                c.set_last_message(mid);
            }
        }
        if let Some(line) = self.line(e, b, m, history) {
            e.add_line(b, line);
        }
    }

    /// A message older than those shown (from more(), older than before): put in its place
    /// by time.
    fn show_older(&self, e: &mut Edit, b: u64, m: &Value, before: i64) {
        if let Some(mid) = int(m, "id").filter(|i| *i >= 0) {
            if mid >= before {
                return;
            }
            let mut st = self.state();
            let oldest = st.oldest.entry(b).or_insert(mid);
            *oldest = (*oldest).min(mid);
        }
        if let Some(line) = self.line(e, b, m, true) {
            e.insert_line(b, line);
        }
    }

    /// The line for one of The Lounge's messages (None: not shown), and what it changes
    /// besides (members, nick changes) when it is new rather than history.
    fn line(&self, e: &mut Edit, b: u64, m: &Value, history: bool) -> Option<Line> {
        let net = e.st.bufs.get(&b)?.net;
        let typ = s(m, "type");
        let text = s(m, "text");
        let from = s(&m["from"], "nick");
        let own = m["self"].as_bool().unwrap_or(false);
        let time = parse_time(m);
        // The Lounge marks every line in a conversation with one person a highlight; there
        // only a line that names us is one (the conversation itself is noticed anyway)
        let query =
            e.st.bufs
                .get(&b)
                .is_some_and(|x| x.kind == BufferKind::Query);
        let hl = !own
            && if query {
                let me = e.st.nets.get(&net).map(|n| n.nick.as_str()).unwrap_or("");
                crate::irc::is_highlight(&crate::proto::ISupport::default(), me, &[], &text)
            } else {
                m["highlight"].as_bool().unwrap_or(false)
            };
        let ev =
            |kind: LineKind, args: Vec<String>| Line::event(kind, &from, args).at(time).own(own);
        let mut line = match typ.as_str() {
            "message" => Line::new(LineKind::Privmsg, &from, &text).at(time).own(own),
            "action" => Line::new(LineKind::Action, &from, &text).at(time).own(own),
            "notice" => Line::new(LineKind::Notice, &from, &text).at(time).own(own),
            "motd" => Line::new(LineKind::Motd, &from, &text).at(time),
            "join" => {
                let host = s(m, "hostmask");
                if !history && !own {
                    let mut mem = Member::new(&from);
                    mem.host = Some(host.clone()).filter(|h| !h.is_empty());
                    e.upsert_member(b, mem, true);
                }
                let name =
                    e.st.bufs
                        .get(&b)
                        .map(|x| x.name.clone())
                        .unwrap_or_default();
                ev(LineKind::Join, vec![if own { name } else { host }])
            }
            "part" | "quit" => {
                if !history {
                    e.remove_member(b, &from);
                }
                ev(
                    if typ == "part" {
                        LineKind::Part
                    } else {
                        LineKind::Quit
                    },
                    vec![text],
                )
            }
            "kick" => {
                let victim = s(&m["target"], "nick");
                let me = e.net(net).is_some_and(|n| n.is_self(&victim));
                if !history && !me {
                    e.remove_member(b, &victim);
                }
                ev(LineKind::Kick, vec![victim, text]).own(me)
            }
            "nick" => {
                let new = s(m, "new_nick");
                if !history {
                    e.rename_member(b, &from, &new);
                    e.emit(ModelEvent::NickChanged {
                        network: net,
                        old: from.clone(),
                        new: new.clone(),
                        own,
                    });
                }
                ev(LineKind::Nick, vec![new])
            }
            "topic" => {
                if text.is_empty() {
                    return None;
                }
                let mut l = ev(LineKind::Topic, vec![text]);
                l.code = if from.is_empty() { "is" } else { "set" }.into();
                l
            }
            "mode" | "mode_channel" => {
                let mut l = ev(LineKind::Mode, vec![text]);
                if from.is_empty() {
                    l.code = "channel".into();
                }
                l
            }
            "invite" => ev(LineKind::Invite, vec![s(m, "channel")]),
            "error" => {
                let t = if text.is_empty() { s(m, "error") } else { text };
                if let Some(who) = t.strip_prefix("No such nick: ")
                    && !history
                {
                    e.emit(ModelEvent::Whois {
                        network: net,
                        info: WhoisInfo {
                            nick: who.to_string(),
                            error: true,
                            ..WhoisInfo::default()
                        },
                    });
                }
                Line::new(LineKind::Error, "", &t).at(time)
            }
            "ctcp_request" | "chghost" | "login" | "logout" | "topic_set_by" | "raw" | "away"
            | "back" => return None,
            "whois" => {
                let w = &m["whois"];
                let nick = s(w, "nick");
                let (ident, host) = (s(w, "ident"), s(w, "hostname"));
                if !ident.is_empty() && !host.is_empty() {
                    let uh = format!("{ident}@{host}");
                    for x in e.buffers_of(net) {
                        e.change_member(x, &nick, |mem| {
                            mem.host = Some(uh.clone());
                            false
                        });
                    }
                    e.emit(ModelEvent::UserHost {
                        network: net,
                        nick: nick.clone(),
                        host: uh,
                    });
                }
                let asked = self.state().whois.remove(&nick.to_lowercase());
                if history {
                    // an old answer: as a line only
                } else if asked
                    .is_some_and(|(quiet, t)| quiet && t.elapsed() < Duration::from_secs(15))
                {
                    return None;
                } else {
                    e.emit(ModelEvent::Whois {
                        network: net,
                        info: whois_info(w),
                    });
                    let id = self.state().ids.get(&b).copied();
                    if let Some(id) = id
                        && self.state().whois_windows.remove(&id)
                    {
                        self.emit("input", json!({"target": id, "text": "/close"}));
                        return None;
                    }
                }
                let text = w
                    .as_object()
                    .map(|o| {
                        o.iter()
                            .filter_map(|(k, v)| match v {
                                Value::String(x) if !x.is_empty() => Some(format!("{k}: {x}")),
                                Value::Number(n) => Some(format!("{k}: {n}")),
                                _ => None,
                            })
                            .collect::<Vec<_>>()
                            .join(" · ")
                    })
                    .unwrap_or_default();
                Line::new(LineKind::Whois, "", &text).at(time)
            }
            "ctcp" => {
                let msg = m
                    .get("ctcpMessage")
                    .and_then(Value::as_str)
                    .map(String::from)
                    .unwrap_or(text);
                let mut l = Line::coded(LineKind::Ctcp, "reply", vec![msg]).at(time);
                l.nick = from.clone();
                l
            }
            _ if text.is_empty() => return None,
            _ => Line::new(LineKind::Info, &from, &text).at(time),
        };
        line.highlight = hl;
        line.history = history;
        Some(line)
    }
}

fn whois_info(w: &Value) -> WhoisInfo {
    let opt = |k: &str| Some(s(w, k)).filter(|x| !x.is_empty());
    WhoisInfo {
        nick: s(w, "nick"),
        error: false,
        whowas: false,
        ident: opt("ident"),
        hostname: opt("hostname"),
        real_name: opt("real_name"),
        server: opt("server"),
        server_info: opt("server_info"),
        operator: opt("operator"),
        idle: int(w, "idle"),
        logon: int(w, "logon"),
        channels: opt("channels"),
        account: opt("account"),
        secure: w["secure"].as_bool().unwrap_or(false),
        away: opt("away"),
        actual_host: opt("actual_hostname").or_else(|| opt("actual_host")),
    }
}

/// serverOptions.PREFIX is {prefix: [{symbol, mode}, ...]} (or a plain list of those).
fn server_options(isup: &ISupport, so: &Value) {
    let pre = match &so["PREFIX"] {
        Value::Object(o) => o.get("prefix").cloned().unwrap_or(Value::Null),
        v => v.clone(),
    };
    if let Some(list) = pre.as_array()
        && !list.is_empty()
        && list.iter().all(Value::is_object)
    {
        let syms: String = list.iter().map(|p| s(p, "symbol")).collect();
        let modes: String = list.iter().map(|p| s(p, "mode")).collect();
        if !syms.is_empty() && syms.chars().count() == modes.chars().count() {
            isup.set_prefix(modes, syms);
        }
    }
    if let Some(ct) = so["CHANTYPES"].as_array() {
        let ct: String = ct.iter().filter_map(Value::as_str).collect();
        if !ct.is_empty() {
            isup.set_chantypes(ct);
        }
    }
}
