//! The app: the networks from the settings, connected through the core; what the core tells
//! about them, kept for the window.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use balloon_core::commands::Input;
use balloon_core::conn::ConnConfig;
use balloon_core::irc::{IrcConfig, IrcNetwork};
use balloon_core::lounge::{LoungeConfig, LoungeEvent, LoungeListener};
use balloon_core::lounge_model::LoungeAccount;
use balloon_core::model::{
    BufferInfo, BufferKind, Line, LineKind, ModelEvent, ModelListener, NetworkInfo, Session,
};
use balloon_core::words::status_words;
use gtk::glib;
use serde_json::{Map, Value};

use crate::i18n::{language, tr};
use crate::settings::Settings;
use crate::window::Window;

const CSS: &str = "
.balloon-badge { background-color: alpha(currentColor, 0.15); border-radius: 99px; padding: 0 7px;
                 font-size: smaller; font-weight: bold; min-width: 12px; }
.balloon-badge.highlight { background-color: @accent_bg_color; color: @accent_fg_color; }
.balloon-prefix { font-weight: bold; }
.balloon-row-button { min-width: 24px; min-height: 24px; padding: 0; margin: -4px 0; }
.balloon-close { opacity: 0; }
row:hover .balloon-close, row:selected .balloon-close, .balloon-close:focus-visible { opacity: 0.7; }
row .balloon-close:hover { opacity: 1; }
.balloon-unread { font-weight: bold; }
.balloon-network-row { margin-top: 6px; }
.balloon-topic { font-size: smaller; opacity: 0.8; }
";

/// Our answer to CTCP VERSION.
const VERSION: &str = "Sloppy Balloon IRC";

pub enum Backend {
    Irc(Arc<IrcNetwork>),
    Lounge(Arc<LoungeAccount>),
}

impl Backend {
    pub fn input(&self, buffer: u64, text: &str) -> Input {
        match self {
            Backend::Irc(n) => n.input(buffer, text.to_string()),
            Backend::Lounge(a) => a.input(buffer, text.to_string()),
        }
    }
}

/// A network as the window shows it.
pub struct Net {
    pub info: NetworkInfo,
    /// the settings' id of the network (or The Lounge account) it comes from
    pub config_id: String,
    pub connected: bool,
    pub status: String,
}

/// A buffer (server window, channel or query) as the window shows it.
pub struct Buf {
    pub info: BufferInfo,
    pub unread: u32,
    pub highlights: u32,
}

impl Buf {
    /// What the sidebar calls it: a network's name for its server window.
    pub fn label(&self, app: &App) -> String {
        if self.info.kind == BufferKind::Server {
            app.nets
                .borrow()
                .get(&self.info.network)
                .map_or_else(|| self.info.name.clone(), |n| n.info.name.clone())
        } else {
            self.info.name.clone()
        }
    }
}

/// What reaches the main loop from the core's threads.
enum Event {
    Model(Box<ModelEvent>),
    Lounge(String, LoungeEvent),
}

struct ToMain(async_channel::Sender<Event>);

impl ModelListener for ToMain {
    fn on_model(&self, e: ModelEvent) {
        let _ = self.0.send_blocking(Event::Model(Box::new(e)));
    }
}

struct LoungeToMain(String, async_channel::Sender<Event>);

impl LoungeListener for LoungeToMain {
    fn on_event(&self, e: LoungeEvent) {
        let _ = self.1.send_blocking(Event::Lounge(self.0.clone(), e));
    }
}

pub struct App {
    pub gtk: adw::Application,
    pub settings: Rc<Settings>,
    pub session: Arc<Session>,
    tx: async_channel::Sender<Event>,
    /// settings id -> its backend
    pub backends: RefCell<HashMap<String, Backend>>,
    pub nets: RefCell<HashMap<u64, Net>>,
    pub bufs: RefCell<HashMap<u64, Buf>>,
    pub win: RefCell<Option<Rc<Window>>>,
    /// buffers to show once they are there (asked for before they came)
    pending_open: RefCell<Vec<u64>>,
    started: Cell<bool>,
    css: gtk::CssProvider,
}

impl App {
    pub fn new(gtk: &adw::Application) -> Rc<App> {
        let settings = Settings::open();
        crate::i18n::set_language(&settings.str("language"));
        let (tx, rx) = async_channel::unbounded();
        let session = Session::new(Arc::new(ToMain(tx.clone())));
        let app = Rc::new(App {
            gtk: gtk.clone(),
            settings,
            session,
            tx,
            backends: RefCell::new(HashMap::new()),
            nets: RefCell::new(HashMap::new()),
            bufs: RefCell::new(HashMap::new()),
            win: RefCell::new(None),
            pending_open: RefCell::new(Vec::new()),
            started: Cell::new(false),
            css: gtk::CssProvider::new(),
        });
        if let Some(d) = gtk::gdk::Display::default() {
            gtk::style_context_add_provider_for_display(
                &d,
                &app.css,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }
        app.update_css();
        let weak = Rc::downgrade(&app);
        glib::spawn_future_local(async move {
            while let Ok(e) = rx.recv().await {
                let Some(app) = weak.upgrade() else { break };
                match e {
                    Event::Model(e) => app.on_model(*e),
                    Event::Lounge(id, e) => app.on_lounge(&id, e),
                }
            }
        });
        app
    }

    pub fn window(&self) -> Option<Rc<Window>> {
        self.win.borrow().clone()
    }

    /// Connect the networks in the settings (once).
    pub fn start(self: &Rc<Self>) {
        if self.started.replace(true) {
            return;
        }
        for cfg in self.settings.networks() {
            self.start_backend(&cfg);
        }
    }

    fn start_backend(self: &Rc<Self>, cfg: &Map<String, Value>) {
        let s = |k: &str| cfg.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let opt = |k: &str| Some(s(k)).filter(|v| !v.is_empty());
        let flag = |k: &str, d: bool| cfg.get(k).and_then(Value::as_bool).unwrap_or(d);
        let id = s("id");
        let backend = if s("type") == "lounge" {
            let config = LoungeConfig {
                url: s("url"),
                user: s("user"),
                password: opt("password"),
                token: opt("token"),
                verify_tls: flag("verify_tls", true),
                quiet_after_secs: 90,
            };
            let a = LoungeAccount::new(
                self.session.clone(),
                config,
                Arc::new(LoungeToMain(id.clone(), self.tx.clone())),
            );
            Backend::Lounge(a)
        } else {
            let n = IrcNetwork::new(self.session.clone(), self.irc_config(cfg));
            // the network is in the session at once: known before its events come
            if let Some(info) = self.session.networks().into_iter().find(|i| i.id == n.id()) {
                self.add_net(info, &id);
            }
            Backend::Irc(n)
        };
        let autoconnect = flag("autoconnect", true);
        match &backend {
            Backend::Irc(n) if autoconnect => n.connect(),
            Backend::Lounge(a) if autoconnect => a.connect(),
            _ => {}
        }
        self.backends.borrow_mut().insert(id, backend);
    }

    fn irc_config(&self, cfg: &Map<String, Value>) -> IrcConfig {
        let s = |k: &str| cfg.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let opt = |k: &str| Some(s(k)).filter(|v| !v.is_empty());
        let tls = cfg.get("tls").and_then(Value::as_bool).unwrap_or(true);
        let port = cfg
            .get("port")
            .and_then(|p| {
                p.as_u64()
                    .or_else(|| p.as_str().and_then(|s| s.parse().ok()))
            })
            .filter(|p| *p > 0)
            .unwrap_or(if tls { 6697 } else { 6667 }) as u16;
        let list = |v: &Value| -> Vec<String> {
            v.as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|w| !w.is_empty())
                .map(String::from)
                .collect()
        };
        IrcConfig {
            conn: ConnConfig {
                host: s("host"),
                port,
                tls,
                verify_tls: cfg
                    .get("verify_tls")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
                password: opt("password"),
                nick: opt("nick").unwrap_or_else(|| "balloon".into()),
                alt_nick: opt("alt_nick"),
                username: opt("username"),
                realname: opt("realname"),
                sasl_user: opt("sasl_user"),
                sasl_password: opt("sasl_password"),
                fallback_encoding: opt("fallback_encoding"),
                ping_after_secs: 60,
                lost_after_secs: 240,
            },
            name: opt("name"),
            autojoin: list(cfg.get("autojoin").unwrap_or(&Value::Null)),
            show_motd: self.settings.bool("show_motd"),
            highlight_words: list(&self.settings.get("highlight_words")),
            version: VERSION.into(),
        }
    }

    /// The settings id of the backend a core network belongs to.
    fn config_of(&self, network: u64) -> Option<String> {
        self.backends.borrow().iter().find_map(|(id, b)| match b {
            Backend::Irc(n) if n.id() == network => Some(id.clone()),
            Backend::Lounge(a) if a.networks().contains(&network) => Some(id.clone()),
            _ => None,
        })
    }

    pub fn backend_of<R>(&self, network: u64, f: impl FnOnce(&Backend) -> R) -> Option<R> {
        let id = self
            .nets
            .borrow()
            .get(&network)
            .map(|n| n.config_id.clone())?;
        self.backends.borrow().get(&id).map(f)
    }

    fn add_net(&self, info: NetworkInfo, config_id: &str) {
        let w = status_words(info.status.clone(), language());
        let id = info.id;
        self.nets.borrow_mut().insert(
            id,
            Net {
                info,
                config_id: config_id.into(),
                connected: w.connected,
                status: w.text,
            },
        );
        for b in self.session.buffers(id) {
            self.add_buf(b);
        }
        if let Some(w) = self.window() {
            w.buffers_changed();
        }
    }

    fn add_buf(&self, info: BufferInfo) {
        let id = info.id;
        let (unread, highlights) = (info.unread, info.highlights);
        self.bufs.borrow_mut().entry(id).or_insert(Buf {
            info,
            unread,
            highlights,
        });
    }

    // ------------------------------------------------------------ what the core tells

    fn on_model(self: &Rc<Self>, e: ModelEvent) {
        let win = self.window();
        match e {
            ModelEvent::NetworkAdded { network } | ModelEvent::NetworkChanged { network } => {
                let id = network.id;
                let known = self.nets.borrow().contains_key(&id);
                if !known {
                    if let Some(cfg) = self.config_of(id) {
                        self.add_net(network, &cfg);
                    }
                    return;
                }
                let w = status_words(network.status.clone(), language());
                if let Some(n) = self.nets.borrow_mut().get_mut(&id) {
                    n.info = network;
                    n.connected = w.connected;
                    n.status = w.text;
                }
                if let Some(win) = win {
                    win.network_changed(id);
                }
            }
            ModelEvent::NetworkRemoved { network } => {
                self.nets.borrow_mut().remove(&network);
                self.bufs
                    .borrow_mut()
                    .retain(|_, b| b.info.network != network);
                if let Some(win) = win {
                    win.buffers_changed();
                }
            }
            ModelEvent::BufferAdded { buffer } => {
                let id = buffer.id;
                if !self.nets.borrow().contains_key(&buffer.network) {
                    return;
                }
                self.add_buf(buffer);
                if let Some(win) = &win {
                    win.buffers_changed();
                }
                let pending = self.pending_open.borrow().contains(&id);
                if pending {
                    self.pending_open.borrow_mut().retain(|b| *b != id);
                    if let Some(win) = win {
                        win.show_buffer(Some(id));
                    }
                }
            }
            ModelEvent::BufferChanged { buffer } => {
                let id = buffer.id;
                let renamed;
                if let Some(b) = self.bufs.borrow_mut().get_mut(&id) {
                    renamed = b.info.name != buffer.name;
                    if buffer.muted == Some(true) {
                        b.unread = 0;
                    }
                    b.info = buffer;
                } else {
                    self.add_buf(buffer);
                    renamed = true;
                }
                if let Some(win) = win {
                    if renamed {
                        win.buffers_changed();
                    }
                    win.buffer_changed(id);
                }
            }
            ModelEvent::BufferRemoved { buffer } => {
                self.bufs.borrow_mut().remove(&buffer);
                if let Some(win) = win {
                    win.buffer_removed(buffer);
                }
            }
            ModelEvent::LineAdded { buffer, line } => self.on_line(buffer, line),
            ModelEvent::Cleared { buffer } => {
                if let Some(win) = win {
                    win.buffer_cleared(buffer);
                }
            }
            ModelEvent::MembersReset { buffer, .. }
            | ModelEvent::MemberChanged { buffer, .. }
            | ModelEvent::MemberRemoved { buffer, .. }
            | ModelEvent::MemberRenamed { buffer, .. } => {
                if let Some(win) = win {
                    win.members_changed(buffer);
                }
            }
            ModelEvent::WantOpen { buffer } => self.want_open(buffer),
            ModelEvent::Welcome { network } => self.on_welcome(network),
            _ => {}
        }
    }

    fn on_line(self: &Rc<Self>, buffer: u64, line: Line) {
        let win = self.window();
        if let Some(w) = &win {
            w.line_added(buffer, &line);
        }
        let talk = matches!(
            line.kind,
            LineKind::Privmsg | LineKind::Action | LineKind::Notice
        );
        if line.history || !talk || line.own {
            return;
        }
        let shown = win.as_ref().is_some_and(|w| w.current() == Some(buffer));
        let muted = self.is_muted(buffer);
        let query = self
            .bufs
            .borrow()
            .get(&buffer)
            .is_some_and(|b| b.info.kind == BufferKind::Query);
        let hl = line.highlight || (query && line.kind != LineKind::Notice && !muted);
        if !shown && (hl || !muted) {
            if let Some(b) = self.bufs.borrow_mut().get_mut(&buffer) {
                b.unread += 1;
                if hl {
                    b.highlights += 1;
                }
            }
            if let Some(w) = win {
                w.buffer_changed(buffer);
            }
        }
    }

    /// Logged in to an IRC network: the user's own commands ("perform").
    fn on_welcome(self: &Rc<Self>, network: u64) {
        let Some(id) = self
            .nets
            .borrow()
            .get(&network)
            .map(|n| n.config_id.clone())
        else {
            return;
        };
        let Some(cfg) = self
            .settings
            .networks()
            .into_iter()
            .find(|n| n.get("id").and_then(Value::as_str) == Some(&id))
        else {
            return;
        };
        let server = self.nets.borrow().get(&network).map(|n| n.info.server);
        for cmd in cfg
            .get("perform")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if let (Some(server), false) = (server, cmd.trim().is_empty()) {
                self.send_input(server, cmd.trim());
            }
        }
    }

    fn on_lounge(self: &Rc<Self>, id: &str, e: LoungeEvent) {
        let (text, error) = match e {
            LoungeEvent::Token { token } => {
                self.settings.edit_network(id, |n| {
                    n.insert("token".into(), token.clone().into());
                    if !token.is_empty() {
                        n.insert("password".into(), "".into());
                    }
                });
                return;
            }
            LoungeEvent::Connecting { .. } | LoungeEvent::Connected | LoungeEvent::LoggingIn => {
                return;
            }
            LoungeEvent::BadAddress { url } => {
                (format!("{}: {url}", tr("Not a The Lounge address")), true)
            }
            LoungeEvent::ConnectFailed { message } => (
                format!("{}: {message}", tr("Cannot reach The Lounge")),
                true,
            ),
            LoungeEvent::LoginFailed => (
                tr("Login to The Lounge failed: check user name and password"),
                true,
            ),
            LoungeEvent::Refused => (tr("The Lounge refused the connection"), true),
            LoungeEvent::SignedOut => (tr("Signed out of The Lounge"), true),
            LoungeEvent::Lost { .. } => (tr("Connection to The Lounge lost"), true),
            _ => return,
        };
        if let Some(w) = self.window() {
            w.toast(&text);
        }
        if error {
            eprintln!("The Lounge ({id}): {text}");
        }
    }

    // ------------------------------------------------------------ doing

    pub fn is_muted(&self, buffer: u64) -> bool {
        let bufs = self.bufs.borrow();
        let Some(b) = bufs.get(&buffer) else {
            return false;
        };
        if let Some(m) = b.info.muted {
            return m;
        }
        let net = self
            .nets
            .borrow()
            .get(&b.info.network)
            .map(|n| n.info.name.to_lowercase())
            .unwrap_or_default();
        let key = format!("{net}/{}", b.info.name.to_lowercase());
        self.settings
            .get("muted")
            .as_array()
            .is_some_and(|a| a.iter().any(|k| k.as_str() == Some(&key)))
    }

    /// A line the user typed in buffer: the core carries it out; what is left is the app's.
    pub fn send_input(self: &Rc<Self>, buffer: u64, text: &str) {
        let Some(network) = self.bufs.borrow().get(&buffer).map(|b| b.info.network) else {
            return;
        };
        let Some(r) = self.backend_of(network, |b| b.input(buffer, text)) else {
            return;
        };
        match r {
            Input::Done => {}
            Input::Open { buffer } => self.want_open(buffer),
            Input::Close { buffer } => self.close_buffer(buffer),
            Input::Clear { buffer } => self.session.clear(buffer),
            Input::Nick { nick } => {
                if let Some(id) = self
                    .nets
                    .borrow()
                    .get(&network)
                    .map(|n| n.config_id.clone())
                {
                    self.settings.edit_network(&id, |n| {
                        n.insert("nick".into(), nick.into());
                    });
                }
            }
            // the comic, the ban list and WHOIS come with their parts of the window
            Input::Appear { .. } | Input::Bans { .. } | Input::Whois { .. } => {}
        }
    }

    /// Show a buffer, now or as soon as it is there.
    pub fn want_open(self: &Rc<Self>, buffer: u64) {
        if self.bufs.borrow().contains_key(&buffer) {
            if let Some(w) = self.window() {
                w.show_buffer(Some(buffer));
            }
        } else {
            self.pending_open.borrow_mut().push(buffer);
        }
    }

    /// Leave and close a channel, close a query.
    pub fn close_buffer(self: &Rc<Self>, buffer: u64) {
        let Some((network, kind)) = self
            .bufs
            .borrow()
            .get(&buffer)
            .map(|b| (b.info.network, b.info.kind))
        else {
            return;
        };
        if kind == BufferKind::Server {
            return; // removing a network comes with the network settings
        }
        self.backend_of(network, |b| match b {
            Backend::Irc(n) => n.close(buffer, None),
            Backend::Lounge(a) => a.close(buffer),
        });
    }

    /// The user looks at buffer now.
    pub fn opened(&self, buffer: u64) {
        let Some(network) = self.bufs.borrow().get(&buffer).map(|b| b.info.network) else {
            return;
        };
        if let Some(b) = self.bufs.borrow_mut().get_mut(&buffer) {
            b.unread = 0;
            b.highlights = 0;
        }
        self.backend_of(network, |b| match b {
            Backend::Irc(n) => n.set_active(Some(buffer)),
            Backend::Lounge(a) => a.open(buffer),
        });
    }

    /// The buffers in the sidebar's order: per network its server window, then the channels,
    /// then the queries, each by name.
    pub fn ordered(&self) -> Vec<u64> {
        let nets = self.nets.borrow();
        let bufs = self.bufs.borrow();
        let mut order: Vec<&Net> = nets.values().collect();
        order.sort_by_key(|n| n.info.id);
        let mut out = Vec::new();
        for n in order {
            out.push(n.info.server);
            let mut rest: Vec<&Buf> = bufs
                .values()
                .filter(|b| b.info.network == n.info.id && b.info.kind != BufferKind::Server)
                .collect();
            rest.sort_by_key(|b| {
                (
                    b.info.kind != BufferKind::Channel,
                    b.info.name.to_lowercase(),
                )
            });
            out.extend(rest.iter().map(|b| b.info.id));
        }
        out
    }

    /// Connect the network a buffer is in (again).
    pub fn connect_buffer(&self, buffer: u64) {
        let Some(network) = self.bufs.borrow().get(&buffer).map(|b| b.info.network) else {
            return;
        };
        self.backend_of(network, |b| match b {
            Backend::Irc(n) => n.connect(),
            Backend::Lounge(a) => {
                if a.is_connected() {
                    a.disconnect(true);
                } else {
                    a.connect();
                }
            }
        });
    }

    /// The app's own look: the text font and theme, the badges in the sidebar.
    pub fn update_css(&self) {
        let th = crate::theme::text_theme(&self.settings.str("text_theme"));
        let font = self.settings.str("text_font");
        let fd = gtk::pango::FontDescription::from_string(if font.is_empty() {
            "Monospace 11"
        } else {
            &font
        });
        let size = if fd.size() > 0 {
            fd.size() as f64 / gtk::pango::SCALE as f64
        } else {
            11.0
        };
        let family = fd
            .family()
            .map_or("Monospace".to_string(), |f| f.to_string());
        let mut css =
            format!(".balloon-chat {{ font-family: \"{family}\"; font-size: {size}pt; }}\n");
        if let (Some(bg), Some(fg)) = (th.bg, th.fg) {
            css += &format!(
                ".balloon-chat, .balloon-chat text {{ background-color: {bg}; color: {fg}; }}\n"
            );
        }
        css += CSS;
        self.css.load_from_string(&css);
    }

    pub fn quit(&self) {
        for b in self.backends.borrow().values() {
            match b {
                Backend::Irc(n) => n.disconnect(Some("Sloppy Balloon".into()), false),
                Backend::Lounge(a) => a.disconnect(false),
            }
        }
        self.settings.save();
    }
}
