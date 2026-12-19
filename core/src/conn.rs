//! One IRC connection: TCP and TLS, logging in (CAP, SASL PLAIN, NICK/USER, another nick when
//! it is taken), PING/PONG, finding a dead connection, flood control and reconnecting.
//!
//! It runs on the core's own threads and tells the app what happens through a
//! [`ConnListener`]: as events with data, never as text, so each app words them in its own
//! language. Every message from the server reaches the app, except those the connection
//! handles itself (PING, CAP, AUTHENTICATE, the SASL replies, and nick replies while logging in).

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use base64::Engine;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, SignatureScheme};
use rustls_platform_verifier::BuilderVerifierExt;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::sync::mpsc;

use crate::proto::{Message, build, parse};

/// IRCv3 capabilities asked for when the server has them (and "sasl" when there is a SASL login).
pub const WANTED_CAPS: &[&str] = &[
    "account-notify",
    "account-tag",
    "away-notify",
    "cap-notify",
    "chghost",
    "extended-join",
    "invite-notify",
    "message-tags",
    "multi-prefix",
    "server-time",
    "setname",
    "userhost-in-names",
];

const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
const PING_CHECK: Duration = Duration::from_secs(20);
const MAX_LINE: usize = 1 << 20;
const BURST: f64 = 6.0;
const LINE_EVERY: f64 = 0.6;

/// How to reach a server and who to be there.
#[derive(Debug, Clone, uniffi::Record)]
pub struct ConnConfig {
    pub host: String,
    pub port: u16,
    pub tls: bool,
    /// false: take any certificate (for servers with a self-made one).
    #[uniffi(default = true)]
    pub verify_tls: bool,
    #[uniffi(default = None)]
    pub password: Option<String>,
    pub nick: String,
    #[uniffi(default = None)]
    pub alt_nick: Option<String>,
    #[uniffi(default = None)]
    pub username: Option<String>,
    #[uniffi(default = None)]
    pub realname: Option<String>,
    #[uniffi(default = None)]
    pub sasl_user: Option<String>,
    #[uniffi(default = None)]
    pub sasl_password: Option<String>,
    /// For lines that are not UTF-8 ("latin1", "windows-1252", ...).
    #[uniffi(default = None)]
    pub fallback_encoding: Option<String>,
    /// Quiet this long: send a PING.
    #[uniffi(default = 60)]
    pub ping_after_secs: u32,
    /// Quiet this long: the connection is dead.
    #[uniffi(default = 240)]
    pub lost_after_secs: u32,
}

#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum LostReason {
    ClosedByServer,
    /// Quiet for too long, also after a PING.
    NoAnswer,
    Error {
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum ConnEvent {
    Connecting {
        host: String,
        port: u16,
        tls: bool,
    },
    ConnectFailed {
        message: String,
    },
    /// The socket (and TLS) is up; logging in now.
    Connected,
    /// The server welcomed us (001) as this nick.
    Registered {
        nick: String,
    },
    NickTaken {
        taken: String,
        trying: String,
    },
    SaslLoggedIn,
    /// 902, 904 (wrong name or password), 905, 906 or 908.
    SaslFailed {
        code: u16,
    },
    /// The server has SASL, but not the PLAIN way of logging in.
    SaslNoPlain,
    Message {
        message: Message,
    },
    Lost {
        reason: LostReason,
        quiet_secs: u32,
    },
    /// Closed because the app asked.
    Closed,
    Reconnecting {
        seconds: u32,
    },
    /// For a log of the connection (stderr): what happens, in English.
    Trace {
        text: String,
    },
}

/// The app's side: told about everything that happens. Called on the core's threads.
#[uniffi::export(with_foreign)]
pub trait ConnListener: Send + Sync {
    fn on_event(&self, event: ConnEvent);
}

enum Cmd {
    Send(String),
    SendNow(String),
    Quit {
        reason: Option<String>,
        reconnect: bool,
    },
    ConnectNow,
}

#[derive(Default)]
struct State {
    want: bool,
    connected: bool,
    registered: bool,
    caps: BTreeSet<String>,
    nick: String,
    backoff: u32,
}

struct Shared {
    cfg: Mutex<ConnConfig>,
    listener: Arc<dyn ConnListener>,
    state: Mutex<State>,
    tx: Mutex<Option<mpsc::UnboundedSender<Cmd>>>,
}

impl Shared {
    fn emit(&self, e: ConnEvent) {
        self.listener.on_event(e);
    }
    fn trace(&self, text: String) {
        self.emit(ConnEvent::Trace { text });
    }
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn cfg(&self) -> ConnConfig {
        self.cfg.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

pub(crate) fn runtime() -> &'static tokio::runtime::Runtime {
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("balloon-core")
            .enable_all()
            .build()
            .expect("the core's threads")
    })
}

/// A connection to one IRC server. Nothing happens until connect().
#[derive(uniffi::Object)]
pub struct Connection {
    shared: Arc<Shared>,
}

#[uniffi::export]
impl Connection {
    #[uniffi::constructor]
    pub fn new(config: ConnConfig, listener: Arc<dyn ConnListener>) -> Arc<Self> {
        let nick = config.nick.clone();
        Arc::new(Connection {
            shared: Arc::new(Shared {
                cfg: Mutex::new(config),
                listener,
                state: Mutex::new(State {
                    nick,
                    backoff: 5,
                    ..State::default()
                }),
                tx: Mutex::new(None),
            }),
        })
    }

    /// Connect, and keep connecting after the connection is lost, until disconnect().
    /// While waiting to reconnect, this connects at once.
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
        let shared = self.shared.clone();
        runtime().spawn(supervise(shared, rx));
    }

    /// Close the connection; with a reason, say QUIT first. reconnect: connect again after.
    pub fn disconnect(&self, reason: Option<String>, reconnect: bool) {
        self.shared.state().want = reconnect;
        let tx = self.shared.tx.lock().unwrap_or_else(|e| e.into_inner());
        if tx
            .as_ref()
            .is_none_or(|t| t.send(Cmd::Quit { reason, reconnect }).is_err())
        {
            drop(tx);
            self.shared.emit(ConnEvent::Closed);
        }
    }

    /// Send a line, with flood control: bursts of six, then one line every 0.6 s.
    pub fn send(&self, line: String) {
        self.command(Cmd::Send(line));
    }

    /// Send a line now, past the flood control (replies the server waits for).
    pub fn send_now(&self, line: String) {
        self.command(Cmd::SendNow(line));
    }

    /// New settings, for the next login (a /nick before the server welcomed us, say).
    pub fn set_config(&self, config: ConnConfig) {
        *self.shared.cfg.lock().unwrap_or_else(|e| e.into_inner()) = config;
    }

    pub fn is_connected(&self) -> bool {
        self.shared.state().connected
    }

    /// Welcomed by the server (after 001).
    pub fn is_registered(&self) -> bool {
        self.shared.state().registered
    }

    /// The IRCv3 capabilities the server agreed to.
    pub fn caps(&self) -> Vec<String> {
        self.shared.state().caps.iter().cloned().collect()
    }
}

impl Connection {
    fn command(&self, c: Cmd) {
        if let Some(t) = self
            .shared
            .tx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            let _ = t.send(c);
        }
    }
}

enum Outcome {
    Quit { reconnect: bool },
    Lost,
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
        match session(&shared, &mut rx).await {
            Outcome::Quit { reconnect } => {
                shared.emit(ConnEvent::Closed);
                if !reconnect {
                    if again(&shared, &mut rx) {
                        wait_first = false;
                        continue;
                    }
                    return;
                }
            }
            Outcome::Lost => {
                if !shared.state().want {
                    if again(&shared, &mut rx) {
                        wait_first = false;
                        continue;
                    }
                    return;
                }
            }
        }
    }
}

/// About to stop: did a connect() come in meanwhile? Then go on. Otherwise stop taking
/// commands (under the same lock connect() sends with, so none falls in between).
fn again(shared: &Shared, rx: &mut mpsc::UnboundedReceiver<Cmd>) -> bool {
    let mut tx = shared.tx.lock().unwrap_or_else(|e| e.into_inner());
    let mut connect = false;
    while let Ok(c) = rx.try_recv() {
        match c {
            Cmd::ConnectNow => connect = true,
            Cmd::Quit { .. } => connect = false,
            _ => {}
        }
    }
    if !connect {
        *tx = None;
        shared.state().want = false;
    }
    connect
}

/// Wait before connecting again (longer each time); false when told to stop meanwhile.
async fn reconnect_wait(shared: &Shared, rx: &mut mpsc::UnboundedReceiver<Cmd>) -> bool {
    let delay = {
        let mut st = shared.state();
        let d = st.backoff;
        st.backoff = (st.backoff * 2).min(120);
        d
    };
    shared.trace(format!("reconnecting in {delay} s"));
    shared.emit(ConnEvent::Reconnecting { seconds: delay });
    let wait = tokio::time::sleep(Duration::from_secs(delay.into()));
    tokio::pin!(wait);
    loop {
        tokio::select! {
            _ = &mut wait => return true,
            c = rx.recv() => match c {
                Some(Cmd::ConnectNow) => return true,
                Some(Cmd::Quit { reconnect: false, .. }) | None => {
                    shared.emit(ConnEvent::Closed);
                    return false;
                }
                _ => {} // nothing to send lines on while waiting
            },
        }
    }
}

pub(crate) trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}

async fn open(cfg: &ConnConfig) -> Result<Box<dyn Stream>, String> {
    open_stream(&cfg.host, cfg.port, cfg.tls, cfg.verify_tls).await
}

/// TCP, and TLS over it when asked; the certificate checked against the system's unless verify is false.
pub(crate) async fn open_stream(
    host: &str,
    port: u16,
    tls: bool,
    verify: bool,
) -> Result<Box<dyn Stream>, String> {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let addr = (host, port);
    let tcp = tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(addr))
        .await
        .map_err(|_| "timed out".to_string())?
        .map_err(|e| e.to_string())?;
    let _ = tcp.set_nodelay(true);
    if !tls {
        return Ok(Box::new(tcp));
    }
    let tls = tls_config(verify).map_err(|e| e.to_string())?;
    let name = ServerName::try_from(host.to_string()).map_err(|e| e.to_string())?;
    let conn = tokio_rustls::TlsConnector::from(Arc::new(tls)).connect(name, tcp);
    let s = tokio::time::timeout(CONNECT_TIMEOUT, conn)
        .await
        .map_err(|_| "TLS handshake timed out".to_string())?
        .map_err(|e| e.to_string())?;
    Ok(Box::new(s))
}

fn tls_config(verify: bool) -> Result<ClientConfig, rustls::Error> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let builder = ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()?;
    Ok(if verify {
        builder.with_platform_verifier()?.with_no_client_auth()
    } else {
        builder
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(AcceptAny(provider)))
            .with_no_client_auth()
    })
}

/// For verify_tls = false: any certificate, as long as the handshake itself is sound.
#[derive(Debug)]
struct AcceptAny(Arc<rustls::crypto::CryptoProvider>);

impl ServerCertVerifier for AcceptAny {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// Read up to the end of a line into buf (without the line end; at most MAX_LINE bytes);
/// None at the end of the stream. Safe to cancel: what was read stays in buf, so the caller
/// empties buf only after taking a whole line.
async fn read_line<R: AsyncBufRead + Unpin>(
    r: &mut R,
    buf: &mut Vec<u8>,
) -> std::io::Result<Option<()>> {
    loop {
        let chunk = r.fill_buf().await?;
        if chunk.is_empty() {
            return Ok(if buf.is_empty() { None } else { Some(()) });
        }
        match chunk.iter().position(|&b| b == b'\n') {
            Some(i) => {
                if buf.len() < MAX_LINE {
                    buf.extend_from_slice(&chunk[..i]);
                }
                r.consume(i + 1);
                while buf.last() == Some(&b'\r') {
                    buf.pop();
                }
                return Ok(Some(()));
            }
            None => {
                let n = chunk.len();
                if buf.len() < MAX_LINE {
                    buf.extend_from_slice(chunk);
                }
                r.consume(n);
            }
        }
    }
}

/// UTF-8, or else the fallback encoding (Windows-1252 when none or an unknown one is set).
pub(crate) fn decode(bytes: &[u8], fallback: Option<&str>) -> String {
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.to_string();
    }
    let enc = fallback
        .and_then(|l| {
            encoding_rs::Encoding::for_label(l.as_bytes())
                .or_else(|| encoding_rs::Encoding::for_label(l.replace(['-', '_'], "").as_bytes()))
        })
        .unwrap_or(encoding_rs::WINDOWS_1252);
    enc.decode_without_bom_handling(bytes).0.into_owned()
}

/// Logging in: CAP negotiation, SASL and trying other nicks.
struct Login {
    cap_ls: HashMap<String, String>,
    negotiating: bool,
    nick_tries: usize,
}

struct Session<'a> {
    shared: &'a Arc<Shared>,
    cfg: ConnConfig,
    writer: tokio::io::WriteHalf<Box<dyn Stream>>,
    queue: VecDeque<String>,
    tokens: f64,
    last_fill: Instant,
    login: Login,
}

impl Session<'_> {
    async fn write(&mut self, line: &str) -> std::io::Result<()> {
        let mut data = line.replace(['\r', '\n'], " ").into_bytes();
        data.extend_from_slice(b"\r\n");
        self.writer.write_all(&data).await
    }

    fn refill(&mut self) {
        let now = Instant::now();
        self.tokens = (self.tokens + now.duration_since(self.last_fill).as_secs_f64() / LINE_EVERY)
            .min(BURST);
        self.last_fill = now;
    }

    async fn drain(&mut self) -> std::io::Result<()> {
        self.refill();
        while self.tokens >= 1.0 {
            let Some(line) = self.queue.pop_front() else {
                break;
            };
            self.tokens -= 1.0;
            self.write(&line).await?;
        }
        Ok(())
    }

    /// When the next queued line may go.
    fn next_send(&self) -> Option<tokio::time::Instant> {
        if self.queue.is_empty() {
            return None;
        }
        let wait = ((1.0 - self.tokens).max(0.0) * LINE_EVERY).max(0.01);
        Some(tokio::time::Instant::from_std(self.last_fill) + Duration::from_secs_f64(wait))
    }

    async fn cap_end(&mut self) -> std::io::Result<()> {
        if self.login.negotiating {
            self.login.negotiating = false;
            self.write("CAP END").await?;
        }
        Ok(())
    }

    /// The connection's own part of a message; false when the app need not see it.
    async fn handle(&mut self, m: &Message) -> std::io::Result<bool> {
        let p = |i: usize| m.params.get(i).map(String::as_str).unwrap_or("");
        match m.command.as_str() {
            "PING" => {
                let line = build("PONG".into(), m.params.clone()).unwrap_or_else(|_| "PONG".into());
                self.write(&line).await?;
                Ok(false)
            }
            "CAP" => {
                self.on_cap(m).await?;
                Ok(false)
            }
            "AUTHENTICATE" => {
                if p(0) == "+" {
                    let user = self.cfg.sasl_user.clone().unwrap_or_default();
                    let pw = self.cfg.sasl_password.clone().unwrap_or_default();
                    let payload = base64::engine::general_purpose::STANDARD
                        .encode(format!("{user}\0{user}\0{pw}"));
                    for chunk in payload.as_bytes().chunks(400) {
                        self.write(&format!("AUTHENTICATE {}", String::from_utf8_lossy(chunk)))
                            .await?;
                    }
                    if payload.len() % 400 == 0 {
                        self.write("AUTHENTICATE +").await?;
                    }
                }
                Ok(false)
            }
            "001" => {
                let nick = p(0).to_string();
                {
                    let mut st = self.shared.state();
                    st.registered = true;
                    st.backoff = 5;
                    st.nick = nick.clone();
                }
                self.shared.trace("logged in".into());
                self.shared.emit(ConnEvent::Registered { nick });
                Ok(true)
            }
            "432" | "433" | "436" | "437" if !self.shared.state().registered => {
                self.login.nick_tries += 1;
                let base = self.cfg.nick.clone();
                let nick = match &self.cfg.alt_nick {
                    Some(alt) if !alt.is_empty() && self.login.nick_tries == 1 => alt.clone(),
                    _ => format!("{base}{}", "_".repeat(self.login.nick_tries)),
                };
                let nick: String = nick.chars().take(30).collect();
                self.shared.emit(ConnEvent::NickTaken {
                    taken: p(1).to_string(),
                    trying: nick.clone(),
                });
                self.write(&format!("NICK {nick}")).await?;
                Ok(false)
            }
            "903" => {
                self.shared.emit(ConnEvent::SaslLoggedIn);
                self.cap_end().await?;
                Ok(false)
            }
            "902" | "904" | "905" | "906" | "908" => {
                self.shared.emit(ConnEvent::SaslFailed {
                    code: m.command.parse().unwrap_or(0),
                });
                self.cap_end().await?;
                Ok(false)
            }
            "NICK" => {
                let from = m
                    .prefix
                    .as_deref()
                    .unwrap_or("")
                    .split('!')
                    .next()
                    .unwrap_or("");
                let mut st = self.shared.state();
                if from.eq_ignore_ascii_case(&st.nick) {
                    st.nick = p(0).to_string();
                }
                Ok(true)
            }
            "ERROR" => {
                self.shared.trace(format!("server says: {}", p(0)));
                Ok(true)
            }
            _ => Ok(true),
        }
    }

    async fn on_cap(&mut self, m: &Message) -> std::io::Result<()> {
        let p = |i: usize| m.params.get(i).map(String::as_str).unwrap_or("");
        let last = m.params.last().map(String::as_str).unwrap_or("");
        match p(1).to_uppercase().as_str() {
            "LS" => {
                let more = p(2) == "*";
                let caps = if more { p(3) } else { p(2) };
                for c in caps.split_whitespace() {
                    let (k, v) = c.split_once('=').unwrap_or((c, ""));
                    self.login.cap_ls.insert(k.to_string(), v.to_string());
                }
                if more {
                    return Ok(());
                }
                let mut want: BTreeSet<&str> = WANTED_CAPS
                    .iter()
                    .copied()
                    .filter(|c| self.login.cap_ls.contains_key(*c))
                    .collect();
                if self.cfg.sasl_user.as_deref().is_some_and(|u| !u.is_empty())
                    && self.login.cap_ls.contains_key("sasl")
                {
                    want.insert("sasl");
                }
                if want.is_empty() {
                    self.cap_end().await?;
                } else {
                    let list = want.into_iter().collect::<Vec<_>>().join(" ");
                    self.write(&format!("CAP REQ :{list}")).await?;
                }
            }
            "ACK" => {
                let acked: Vec<&str> = last.split_whitespace().collect();
                {
                    let mut st = self.shared.state();
                    for c in &acked {
                        match c.strip_prefix('-') {
                            Some(gone) => st.caps.remove(gone),
                            None => st.caps.insert(c.to_string()),
                        };
                    }
                }
                if acked.contains(&"sasl") && self.login.negotiating {
                    let mechs = self.login.cap_ls.get("sasl").cloned().unwrap_or_default();
                    if !mechs.is_empty() && !mechs.split(',').any(|x| x == "PLAIN") {
                        self.shared.emit(ConnEvent::SaslNoPlain);
                        self.cap_end().await?;
                    } else {
                        self.write("AUTHENTICATE PLAIN").await?;
                    }
                } else {
                    self.cap_end().await?;
                }
            }
            "NAK" => self.cap_end().await?,
            "NEW" => {
                let have = self.shared.state().caps.clone();
                let want: Vec<&str> = last
                    .split_whitespace()
                    .map(|c| c.split('=').next().unwrap_or(c))
                    .filter(|c| WANTED_CAPS.contains(c) && !have.contains(*c))
                    .collect();
                if !want.is_empty() {
                    self.write(&format!("CAP REQ :{}", want.join(" "))).await?;
                }
            }
            "DEL" => {
                let mut st = self.shared.state();
                for c in last.split_whitespace() {
                    st.caps.remove(c);
                }
            }
            _ => {}
        }
        Ok(())
    }
}

async fn session(shared: &Arc<Shared>, rx: &mut mpsc::UnboundedReceiver<Cmd>) -> Outcome {
    let cfg = shared.cfg();
    shared.emit(ConnEvent::Connecting {
        host: cfg.host.clone(),
        port: cfg.port,
        tls: cfg.tls,
    });
    shared.trace(format!(
        "connecting to {}:{}{}",
        cfg.host,
        cfg.port,
        if cfg.tls { " (TLS)" } else { "" }
    ));
    let stream = tokio::select! {
        s = open(&cfg) => s,
        c = wait_for_quit(rx) => return c,
    };
    let stream = match stream {
        Ok(s) => s,
        Err(message) => {
            shared.trace(format!("cannot connect: {message}"));
            shared.emit(ConnEvent::ConnectFailed { message });
            return Outcome::Lost;
        }
    };
    let (reader, writer) = tokio::io::split(stream);
    let mut reader = BufReader::new(reader);
    {
        let mut st = shared.state();
        st.connected = true;
        st.registered = false;
        st.caps.clear();
        st.nick = cfg.nick.clone();
    }
    shared.emit(ConnEvent::Connected);
    let mut s = Session {
        shared,
        cfg: cfg.clone(),
        writer,
        queue: VecDeque::new(),
        tokens: BURST,
        last_fill: Instant::now(),
        login: Login {
            cap_ls: HashMap::new(),
            negotiating: true,
            nick_tries: 0,
        },
    };
    let outcome = run(&mut s, &mut reader, rx).await;
    {
        let mut st = shared.state();
        st.connected = false;
        st.registered = false;
    }
    outcome
}

/// While connecting: only a quit matters (lines to send are dropped, as when not connected).
async fn wait_for_quit(rx: &mut mpsc::UnboundedReceiver<Cmd>) -> Outcome {
    loop {
        match rx.recv().await {
            Some(Cmd::Quit { reconnect, .. }) => return Outcome::Quit { reconnect },
            None => return Outcome::Quit { reconnect: false },
            _ => {}
        }
    }
}

async fn run(
    s: &mut Session<'_>,
    reader: &mut BufReader<tokio::io::ReadHalf<Box<dyn Stream>>>,
    rx: &mut mpsc::UnboundedReceiver<Cmd>,
) -> Outcome {
    let shared = s.shared.clone();
    let lost = |reason: LostReason, quiet: Duration| {
        let why = match &reason {
            LostReason::ClosedByServer => "closed by the server".to_string(),
            LostReason::NoAnswer => "no answer from the server".to_string(),
            LostReason::Error { message } => message.clone(),
        };
        shared.trace(format!(
            "connection lost: {why} (last data {} s ago)",
            quiet.as_secs()
        ));
        shared.emit(ConnEvent::Lost {
            reason,
            quiet_secs: quiet.as_secs() as u32,
        });
        Outcome::Lost
    };
    let io_lost = |e: std::io::Error, quiet: Duration| {
        lost(
            LostReason::Error {
                message: e.to_string(),
            },
            quiet,
        )
    };

    let cfg = s.cfg.clone();
    let user = cfg
        .username
        .clone()
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| cfg.nick.clone());
    let real = cfg
        .realname
        .clone()
        .filter(|r| !r.is_empty())
        .unwrap_or_else(|| "Sloppy Balloon user".into());
    let mut hello = vec!["CAP LS 302".to_string()];
    if let Some(pw) = cfg.password.as_deref().filter(|p| !p.is_empty()) {
        hello.push(build("PASS".into(), vec![pw.into()]).unwrap_or_default());
    }
    hello.push(build("NICK".into(), vec![cfg.nick.clone()]).unwrap_or_default());
    hello.push(build("USER".into(), vec![user, "0".into(), "*".into(), real]).unwrap_or_default());
    let mut last_rx = Instant::now();
    for line in hello {
        if let Err(e) = s.write(&line).await {
            return io_lost(e, last_rx.elapsed());
        }
    }

    let mut buf = Vec::new();
    let mut pinged = false;
    // look every 20 s (or more often when the limits are shorter, as in the tests)
    let every = PING_CHECK.min(Duration::from_millis(
        u64::from(cfg.ping_after_secs.max(1)) * 500,
    ));
    let mut ticks = tokio::time::interval_at(tokio::time::Instant::now() + every, every);
    loop {
        let next = s.next_send();
        tokio::select! {
            got = read_line(reader, &mut buf) => {
                match got {
                    Ok(None) => return lost(LostReason::ClosedByServer, last_rx.elapsed()),
                    Err(e) => return io_lost(e, last_rx.elapsed()),
                    Ok(Some(())) => {
                        last_rx = Instant::now();
                        pinged = false;
                        let line = decode(&buf, cfg.fallback_encoding.as_deref());
                        buf.clear();
                        if let Some(m) = parse(line) {
                            match s.handle(&m).await {
                                Ok(true) => shared.emit(ConnEvent::Message { message: m }),
                                Ok(false) => {}
                                Err(e) => return io_lost(e, last_rx.elapsed()),
                            }
                        }
                    }
                }
            }
            c = rx.recv() => match c {
                Some(Cmd::Send(line)) => s.queue.push_back(line),
                Some(Cmd::SendNow(line)) => {
                    if let Err(e) = s.write(&line).await {
                        return io_lost(e, last_rx.elapsed());
                    }
                }
                Some(Cmd::ConnectNow) => {}
                Some(Cmd::Quit { reason, reconnect }) => {
                    if let Some(r) = reason {
                        let r = if r.is_empty() { "Sloppy Balloon".to_string() } else { r };
                        let line = build("QUIT".into(), vec![r]).unwrap_or_else(|_| "QUIT".into());
                        if s.write(&line).await.is_ok() {
                            let _ = s.writer.flush().await;
                            tokio::time::sleep(Duration::from_millis(400)).await;
                        }
                    }
                    let _ = s.writer.shutdown().await;
                    return Outcome::Quit { reconnect };
                }
                None => return Outcome::Quit { reconnect: false },
            },
            _ = ticks.tick() => {
                let quiet = last_rx.elapsed();
                if quiet > Duration::from_secs(cfg.lost_after_secs.into()) {
                    return lost(LostReason::NoAnswer, quiet);
                }
                if quiet > Duration::from_secs(cfg.ping_after_secs.into()) && !pinged {
                    shared.trace(format!("quiet for {} s, sending PING", quiet.as_secs()));
                    pinged = true;
                    if let Err(e) = s.write("PING :balloon").await {
                        return io_lost(e, quiet);
                    }
                }
            }
            _ = async { tokio::time::sleep_until(next.unwrap()).await }, if next.is_some() => {}
        }
        if let Err(e) = s.drain().await {
            return io_lost(e, last_rx.elapsed());
        }
    }
}
