//! The connection to The Lounge (thelounge.chat, v4): it stays connected to IRC and keeps the
//! history, and we talk to it as its web page does, with Socket.IO v4 (Engine.IO 4) over a
//! web socket.
//!
//! ```text
//!   <- 0{"sid":...}  Engine.IO open             -> 40          connect to "/"
//!   <- 2             ping                       -> 3           pong
//!   <- 42["auth:start",hash]                    -> 42["auth:perform",{user,password|token,...}]
//!   <- 42["init",{networks:[...],token}]
//!   <- 42["msg",{chan,msg}] join part ...       -> 42["input",{target,text}] names more ...
//! ```
//!
//! This handles the socket, Engine.IO, logging in (with the token The Lounge hands out, or
//! else the password), a quiet connection and reconnecting. The other Socket.IO events go to
//! the app as they are: their name and their data as JSON.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use serde_json::value::RawValue;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;

use crate::conn::{open_stream, runtime};

const CHECK_EVERY: Duration = Duration::from_secs(25);
const MAX_MESSAGE: usize = 64 << 20;

#[derive(Debug, Clone, uniffi::Record)]
pub struct LoungeConfig {
    /// The Lounge's web address ("chat.example.org" or "https://example.org/lounge/").
    pub url: String,
    pub user: String,
    #[uniffi(default = None)]
    pub password: Option<String>,
    /// The token from an earlier login; tried before the password.
    #[uniffi(default = None)]
    pub token: Option<String>,
    #[uniffi(default = true)]
    pub verify_tls: bool,
    /// Nothing heard for this long: the connection is dead.
    #[uniffi(default = 90)]
    pub quiet_after_secs: u32,
}

#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum LoungeEvent {
    Connecting {
        url: String,
    },
    /// The address cannot be used.
    BadAddress {
        url: String,
    },
    ConnectFailed {
        message: String,
    },
    /// The web socket is open.
    Connected,
    LoggingIn,
    /// Wrong user name or password (after a token that no longer works, when there is one).
    LoginFailed,
    /// The Lounge would not let us in (a Socket.IO connect error).
    Refused,
    /// The token to keep for the next login; empty: forget the one there is.
    Token {
        token: String,
    },
    /// Signed out on The Lounge's side (from its settings, say).
    SignedOut,
    /// Any other Socket.IO event: "init", "msg", "join", ... with its data as JSON.
    Event {
        name: String,
        data: Option<String>,
    },
    /// The connection went; the message says why, when there was an error.
    Lost {
        message: Option<String>,
    },
    Reconnecting {
        seconds: u32,
    },
    /// Closed because the app asked.
    Closed,
    /// For a log of the connection (stderr): what happens, in English.
    Trace {
        text: String,
    },
}

#[uniffi::export(with_foreign)]
pub trait LoungeListener: Send + Sync {
    fn on_event(&self, event: LoungeEvent);
}

/// Where the web socket of a Lounge address is.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Address {
    pub tls: bool,
    pub host: String,
    pub port: u16,
    /// ws(s)://host[:port]/path/socket.io/?EIO=4&transport=websocket
    pub socket: String,
    /// scheme://host[:port], for the Origin header
    pub origin: String,
}

pub(crate) fn address(url: &str) -> Option<Address> {
    let url = url.trim();
    let (scheme, rest) = match url.split_once("://") {
        Some((s, r)) => (s.to_ascii_lowercase(), r),
        None => ("https".to_string(), url),
    };
    let tls = match scheme.as_str() {
        "https" | "wss" => true,
        "http" | "ws" => false,
        _ => return None,
    };
    let (netloc, path) = match rest.find(['/', '?', '#']) {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    let netloc = netloc.rsplit('@').next().unwrap_or(netloc);
    let path = path.split(['?', '#']).next().unwrap_or("");
    let (host, port) = if let Some(h) = netloc.strip_prefix('[') {
        let (h, after) = h.split_once(']')?;
        (format!("[{h}]"), after.strip_prefix(':'))
    } else {
        match netloc.rsplit_once(':') {
            Some((h, p)) => (h.to_string(), Some(p)),
            None => (netloc.to_string(), None),
        }
    };
    if host.is_empty() || host.contains(char::is_whitespace) {
        return None;
    }
    let port = match port {
        Some(p) => p.parse().ok()?,
        None if tls => 443,
        None => 80,
    };
    let path = if path.ends_with('/') {
        path.to_string()
    } else {
        format!("{path}/")
    };
    let http = if tls { "https" } else { "http" };
    let ws = if tls { "wss" } else { "ws" };
    let netloc = if Some(port) == [80, 443].into_iter().find(|d| (*d == 443) == tls) {
        host.clone()
    } else {
        format!("{host}:{port}")
    };
    Some(Address {
        tls,
        host,
        port,
        socket: format!("{ws}://{netloc}{path}socket.io/?EIO=4&transport=websocket"),
        origin: format!("{http}://{netloc}"),
    })
}

enum Cmd {
    Send(String),
    Quit { reconnect: bool },
    ConnectNow,
}

#[derive(Default)]
struct State {
    want: bool,
    connected: bool,
    logged_in: bool,
    /// The Lounge has sent "init" once: a new login need only ask for what came after.
    ever_init: bool,
    last_message: i64,
    backoff: u32,
}

struct Shared {
    cfg: Mutex<LoungeConfig>,
    listener: Arc<dyn LoungeListener>,
    state: Mutex<State>,
    tx: Mutex<Option<mpsc::UnboundedSender<Cmd>>>,
}

impl Shared {
    fn emit(&self, e: LoungeEvent) {
        self.listener.on_event(e);
    }
    fn trace(&self, text: String) {
        self.emit(LoungeEvent::Trace { text });
    }
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn cfg(&self) -> std::sync::MutexGuard<'_, LoungeConfig> {
        self.cfg.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// A connection to one Lounge account. Nothing happens until connect().
#[derive(uniffi::Object)]
pub struct LoungeConnection {
    shared: Arc<Shared>,
}

impl LoungeConnection {
    /// The settings it uses now.
    pub(crate) fn config(&self) -> LoungeConfig {
        self.shared.cfg().clone()
    }
}

#[uniffi::export]
impl LoungeConnection {
    #[uniffi::constructor]
    pub fn new(config: LoungeConfig, listener: Arc<dyn LoungeListener>) -> Arc<Self> {
        Arc::new(LoungeConnection {
            shared: Arc::new(Shared {
                cfg: Mutex::new(config),
                listener,
                state: Mutex::new(State {
                    backoff: 3,
                    last_message: -1,
                    ..State::default()
                }),
                tx: Mutex::new(None),
            }),
        })
    }

    /// Connect, and keep connecting after the connection is lost, until disconnect() or a
    /// failed login. While waiting to reconnect, this connects at once.
    pub fn connect(&self) {
        self.shared.state().want = true;
        let mut tx = self.shared.tx.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(t) = tx.as_ref()
            && t.send(Cmd::ConnectNow).is_ok()
        {
            return;
        }
        let (t, rx) = mpsc::unbounded_channel();
        *tx = Some(t);
        runtime().spawn(supervise(self.shared.clone(), rx));
    }

    pub fn disconnect(&self, reconnect: bool) {
        self.shared.state().want = reconnect;
        let tx = self.shared.tx.lock().unwrap_or_else(|e| e.into_inner());
        if tx
            .as_ref()
            .is_none_or(|t| t.send(Cmd::Quit { reconnect }).is_err())
        {
            drop(tx);
            self.shared.emit(LoungeEvent::Closed);
        }
    }

    /// Send a Socket.IO event; data is JSON (an object, a string, ...), or none.
    /// Bad JSON is not sent: false.
    pub fn emit(&self, name: String, data: Option<String>) -> bool {
        let name = serde_json::to_string(&name).unwrap_or_default();
        let frame = match data {
            None => format!("42[{name}]"),
            Some(d) => {
                if serde_json::from_str::<&RawValue>(&d).is_err() {
                    return false;
                }
                format!("42[{name},{d}]")
            }
        };
        if let Some(t) = self
            .shared
            .tx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            let _ = t.send(Cmd::Send(frame));
        }
        true
    }

    /// The newest message id seen: a new login asks only for what came after it.
    pub fn set_last_message(&self, id: i64) {
        let mut st = self.shared.state();
        st.last_message = st.last_message.max(id);
    }

    /// New settings, for the next login.
    pub fn set_config(&self, config: LoungeConfig) {
        *self.shared.cfg() = config;
    }

    pub fn is_connected(&self) -> bool {
        self.shared.state().connected
    }

    /// Logged in: The Lounge sent "init".
    pub fn is_logged_in(&self) -> bool {
        self.shared.state().logged_in
    }
}

enum Outcome {
    Quit {
        reconnect: bool,
    },
    Lost,
    /// Login failed, refused or signed out: no use trying again by ourselves.
    Stop,
}

async fn supervise(shared: Arc<Shared>, mut rx: mpsc::UnboundedReceiver<Cmd>) {
    let mut wait_first = false;
    loop {
        if wait_first && !reconnect_wait(&shared, &mut rx).await {
            if again(&shared, &mut rx) {
                wait_first = false;
                continue;
            }
            return;
        }
        wait_first = true;
        let go_on = match session(&shared, &mut rx).await {
            Outcome::Quit { reconnect } => {
                shared.emit(LoungeEvent::Closed);
                reconnect
            }
            Outcome::Lost => shared.state().want,
            Outcome::Stop => false,
        };
        if !go_on {
            if again(&shared, &mut rx) {
                wait_first = false;
                continue;
            }
            return;
        }
    }
}

/// About to stop: did a connect() come in meanwhile? Then go on; otherwise stop taking commands.
fn again(shared: &Shared, rx: &mut mpsc::UnboundedReceiver<Cmd>) -> bool {
    let mut tx = shared.tx.lock().unwrap_or_else(|e| e.into_inner());
    let mut connect = false;
    while let Ok(c) = rx.try_recv() {
        match c {
            Cmd::ConnectNow => connect = true,
            Cmd::Quit { .. } => connect = false,
            Cmd::Send(_) => {}
        }
    }
    if !connect {
        *tx = None;
        shared.state().want = false;
    }
    connect
}

async fn reconnect_wait(shared: &Shared, rx: &mut mpsc::UnboundedReceiver<Cmd>) -> bool {
    let delay = {
        let mut st = shared.state();
        let d = st.backoff;
        st.backoff = (st.backoff * 2).min(60);
        d
    };
    shared.trace(format!("reconnecting in {delay} s"));
    shared.emit(LoungeEvent::Reconnecting { seconds: delay });
    let wait = tokio::time::sleep(Duration::from_secs(delay.into()));
    tokio::pin!(wait);
    loop {
        tokio::select! {
            _ = &mut wait => return true,
            c = rx.recv() => match c {
                Some(Cmd::ConnectNow) => return true,
                Some(Cmd::Quit { reconnect: false }) | None => {
                    shared.emit(LoungeEvent::Closed);
                    return false;
                }
                _ => {}
            },
        }
    }
}

async fn wait_for_quit(rx: &mut mpsc::UnboundedReceiver<Cmd>) -> Outcome {
    loop {
        match rx.recv().await {
            Some(Cmd::Quit { reconnect }) => return Outcome::Quit { reconnect },
            None => return Outcome::Quit { reconnect: false },
            _ => {}
        }
    }
}

async fn session(shared: &Arc<Shared>, rx: &mut mpsc::UnboundedReceiver<Cmd>) -> Outcome {
    let cfg = shared.cfg().clone();
    let Some(addr) = address(&cfg.url) else {
        shared.emit(LoungeEvent::BadAddress {
            url: cfg.url.clone(),
        });
        return Outcome::Stop;
    };
    shared.emit(LoungeEvent::Connecting {
        url: cfg.url.clone(),
    });
    shared.trace(format!("connecting to {}", addr.socket));
    let open = async {
        let stream = open_stream(&addr.host, addr.port, addr.tls, cfg.verify_tls).await?;
        let mut req = addr
            .socket
            .as_str()
            .into_client_request()
            .map_err(|e| e.to_string())?;
        let h = req.headers_mut();
        h.insert(
            "Origin",
            HeaderValue::from_str(&addr.origin).map_err(|e| e.to_string())?,
        );
        h.insert("User-Agent", HeaderValue::from_static("Sloppy Balloon"));
        let ws_cfg = WebSocketConfig::default()
            .max_message_size(Some(MAX_MESSAGE))
            .max_frame_size(Some(MAX_MESSAGE));
        let handshake = tokio_tungstenite::client_async_with_config(req, stream, Some(ws_cfg));
        match tokio::time::timeout(Duration::from_secs(30), handshake).await {
            Err(_) => Err("timed out".to_string()),
            Ok(Err(e)) => Err(e.to_string()),
            Ok(Ok((ws, _))) => Ok(ws),
        }
    };
    let ws = tokio::select! {
        w = open => w,
        q = wait_for_quit(rx) => return q,
    };
    let mut ws = match ws {
        Ok(ws) => ws,
        Err(message) => {
            shared.trace(format!("cannot connect: {message}"));
            shared.emit(LoungeEvent::ConnectFailed { message });
            return Outcome::Lost;
        }
    };
    {
        let mut st = shared.state();
        st.connected = true;
        st.backoff = 3;
    }
    shared.emit(LoungeEvent::Connected);
    let mut login = Login {
        used_token: false,
        cfg,
    };
    let outcome = run(shared, &mut ws, rx, &mut login).await;
    let _ = tokio::time::timeout(Duration::from_secs(2), ws.close(None)).await;
    let mut st = shared.state();
    st.connected = false;
    st.logged_in = false;
    drop(st);
    outcome
}

struct Login {
    used_token: bool,
    cfg: LoungeConfig,
}

impl Login {
    fn perform(&mut self, shared: &Shared) -> String {
        let mut d = serde_json::Map::new();
        d.insert("user".into(), self.cfg.user.clone().into());
        match self.cfg.token.as_deref().filter(|t| !t.is_empty()) {
            Some(token) => {
                let st = shared.state();
                let last = if st.ever_init { st.last_message } else { -1 };
                d.insert("token".into(), token.into());
                d.insert("lastMessage".into(), last.into());
                d.insert("openChannel".into(), serde_json::Value::Null);
                // false: The Lounge sends its "configuration" (whether it takes uploads)
                d.insert("hasConfig".into(), false.into());
                self.used_token = true;
            }
            None => {
                d.insert(
                    "password".into(),
                    self.cfg.password.clone().unwrap_or_default().into(),
                );
                self.used_token = false;
            }
        }
        shared.emit(LoungeEvent::LoggingIn);
        let arr =
            serde_json::Value::Array(vec!["auth:perform".into(), serde_json::Value::Object(d)]);
        format!("42{arr}")
    }
}

type Ws = tokio_tungstenite::WebSocketStream<Box<dyn crate::conn::Stream>>;

/// What to do after one Engine.IO packet.
enum Step {
    Go,
    Reply(String),
    End(Outcome),
}

fn packet(shared: &Shared, login: &mut Login, s: &str) -> Step {
    let Some(kind) = s.chars().next() else {
        return Step::Go;
    };
    match kind {
        '0' => Step::Reply("40".into()),
        '2' => Step::Reply("3".into()),
        '1' => {
            shared.trace("The Lounge closes the connection".into());
            Step::End(Outcome::Lost)
        }
        '4' => match s.as_bytes().get(1) {
            Some(b'4') => {
                shared.trace(format!("refused: {}", &s[2..]));
                shared.emit(LoungeEvent::Refused);
                Step::End(Outcome::Stop)
            }
            Some(b'2') => {
                let body = s[2..].trim_start_matches(|c: char| c.is_ascii_digit());
                let Ok(arr) = serde_json::from_str::<Vec<&RawValue>>(body) else {
                    return Step::Go;
                };
                let Some(Ok(name)) = arr.first().map(|n| serde_json::from_str::<String>(n.get()))
                else {
                    return Step::Go;
                };
                let data = arr.get(1).map(|d| d.get());
                event(shared, login, name, data)
            }
            _ => Step::Go,
        },
        _ => Step::Go,
    }
}

fn forget_token(shared: &Shared, login: &mut Login) {
    login.cfg.token = None;
    shared.cfg().token = None;
    shared.emit(LoungeEvent::Token {
        token: String::new(),
    });
}

fn event(shared: &Shared, login: &mut Login, name: String, data: Option<&str>) -> Step {
    match name.as_str() {
        "auth:start" => return Step::Reply(login.perform(shared)),
        "auth:failed" => {
            if login.used_token {
                shared.trace("the token no longer works".into());
                forget_token(shared, login);
                if login.cfg.password.as_deref().is_some_and(|p| !p.is_empty()) {
                    return Step::Reply(login.perform(shared));
                }
            }
            shared.trace("login failed".into());
            shared.emit(LoungeEvent::LoginFailed);
            return Step::End(Outcome::Stop);
        }
        "sign-out" => {
            forget_token(shared, login);
            shared.emit(LoungeEvent::SignedOut);
            return Step::End(Outcome::Stop);
        }
        "init" => {
            let token = data
                .and_then(|d| serde_json::from_str::<serde_json::Value>(d).ok())
                .and_then(|v| v.get("token").and_then(|t| t.as_str()).map(String::from))
                .filter(|t| !t.is_empty());
            if let Some(token) = token {
                // logged in with a token from now on: the password need not be kept
                login.cfg.token = Some(token.clone());
                login.cfg.password = None;
                {
                    let mut cfg = shared.cfg();
                    cfg.token = Some(token.clone());
                    cfg.password = None;
                }
                shared.emit(LoungeEvent::Token { token });
            }
            {
                let mut st = shared.state();
                st.ever_init = true;
                st.logged_in = true;
            }
            shared.trace("logged in".into());
        }
        _ => {}
    }
    shared.emit(LoungeEvent::Event {
        name,
        data: data.map(String::from),
    });
    Step::Go
}

async fn run(
    shared: &Shared,
    ws: &mut Ws,
    rx: &mut mpsc::UnboundedReceiver<Cmd>,
    login: &mut Login,
) -> Outcome {
    let quiet_after = Duration::from_secs(login.cfg.quiet_after_secs.max(1).into());
    let every = CHECK_EVERY.min(quiet_after / 3);
    let mut ticks = tokio::time::interval_at(tokio::time::Instant::now() + every, every);
    let mut last_rx = Instant::now();
    let lost = |message: Option<String>| {
        shared.trace(format!(
            "connection lost{}",
            message
                .as_ref()
                .map(|m| format!(": {m}"))
                .unwrap_or_default()
        ));
        shared.emit(LoungeEvent::Lost { message });
        Outcome::Lost
    };
    loop {
        tokio::select! {
            m = ws.next() => {
                let text = match m {
                    None => return lost(None),
                    Some(Err(e)) => return lost(Some(e.to_string())),
                    Some(Ok(WsMessage::Close(_))) => return lost(None),
                    Some(Ok(WsMessage::Text(t))) => t,
                    Some(Ok(_)) => { last_rx = Instant::now(); continue; }
                };
                last_rx = Instant::now();
                match packet(shared, login, text.as_str()) {
                    Step::Go => {}
                    Step::Reply(r) => {
                        if let Err(e) = ws.send(WsMessage::text(r)).await {
                            return lost(Some(e.to_string()));
                        }
                    }
                    Step::End(o) => return o,
                }
            }
            c = rx.recv() => match c {
                Some(Cmd::Send(frame)) => {
                    if let Err(e) = ws.send(WsMessage::text(frame)).await {
                        return lost(Some(e.to_string()));
                    }
                }
                Some(Cmd::ConnectNow) => {}
                Some(Cmd::Quit { reconnect }) => return Outcome::Quit { reconnect },
                None => return Outcome::Quit { reconnect: false },
            },
            _ = ticks.tick() => {
                if last_rx.elapsed() > quiet_after {
                    return lost(Some(format!("nothing heard for {} s", last_rx.elapsed().as_secs())));
                }
                // a web socket ping keeps proxies on the way from closing a quiet connection
                if let Err(e) = ws.send(WsMessage::Ping(Default::default())).await {
                    return lost(Some(e.to_string()));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        let a = address("chat.example.org").unwrap();
        assert_eq!(
            a.socket,
            "wss://chat.example.org/socket.io/?EIO=4&transport=websocket"
        );
        assert_eq!(a.origin, "https://chat.example.org");
        assert_eq!(
            (a.tls, a.host.as_str(), a.port),
            (true, "chat.example.org", 443)
        );
        let a = address(" http://10.0.0.2:9000/lounge ").unwrap();
        assert_eq!(
            a.socket,
            "ws://10.0.0.2:9000/lounge/socket.io/?EIO=4&transport=websocket"
        );
        assert_eq!(a.origin, "http://10.0.0.2:9000");
        let a = address("https://u@[::1]:8443/x/?a=b#c").unwrap();
        assert_eq!((a.host.as_str(), a.port), ("[::1]", 8443));
        assert_eq!(
            a.socket,
            "wss://[::1]:8443/x/socket.io/?EIO=4&transport=websocket"
        );
        assert_eq!(address("http://h:80/").unwrap().origin, "http://h");
        assert_eq!(address("https://h:80/").unwrap().origin, "https://h:80");
        assert!(address("ftp://h").is_none());
        assert!(address("https://h:x").is_none());
        assert!(address("").is_none());
    }
}
