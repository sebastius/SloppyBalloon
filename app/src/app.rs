//! The app: the networks from the settings, connected through the core; what the core tells
//! about them, kept for the window; comics, mentions, notifications and logs.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io::Write as _;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use adw::prelude::*;
use balloon_core::comic::draw::{ComicRenderer, Picture};
use balloon_core::comic::engine::{ArtLibrary, Cast, Comic, ComicListener, Panel};
use balloon_core::comic::text::{appears_as, find_urls, is_image_url};
use balloon_core::commands::Input;
use balloon_core::conn::ConnConfig;
use balloon_core::format::strip;
use balloon_core::irc::{IrcConfig, IrcNetwork};
use balloon_core::lounge::{LoungeConfig, LoungeEvent, LoungeListener};
use balloon_core::lounge_model::LoungeAccount;
use balloon_core::matrix::{MatrixAccount, MatrixConfig, MatrixEvent, MatrixListener};
use balloon_core::model::{
    Ban, BufferInfo, BufferKind, Line, LineKind, ModelEvent, ModelListener, NetStatus, NetworkInfo,
    Session, WhoisInfo,
};
use balloon_core::proto::ISupport;
use balloon_core::words::{line_words, status_words};
use gtk::{gio, glib};
use serde_json::{Map, Value};

use crate::comic::{Renderers, capitalize};
use crate::i18n::{language, tr, trf};
use crate::preview::Previews;
use crate::settings::Settings;
use crate::window::Window;

/// Our answer to CTCP VERSION.
const VERSION: &str = "Sloppy Balloon IRC";
const MAX_MENTIONS: usize = 200;
/// ids of the app's own status networks (a The Lounge account without networks yet)
const STATUS_IDS: u64 = 1 << 60;

const CSS: &str = "
.balloon-reaction { font-size: 1.25em; min-width: 34px; padding: 2px; }
.balloon-reacted { background: alpha(@accent_bg_color, 0.25); }
.balloon-typing-cloud { border: 1px solid alpha(currentColor, 0.45); border-radius: 99px;
                        padding: 0 6px; margin-left: -6px; font-weight: bold;
                        background-color: @view_bg_color; }
.balloon-badge { background-color: alpha(currentColor, 0.15); border-radius: 99px; padding: 0 7px;
                 font-size: smaller; font-weight: bold; min-width: 12px; }
.balloon-badge.highlight { background-color: @accent_bg_color; color: @accent_fg_color; }
.balloon-badge.balloon-corner { font-size: 8pt; padding: 0 4px; min-width: 8px; margin: -4px -8px 0 0; }
.balloon-prefix { font-weight: bold; }
.balloon-preview.flat { padding: 0; }
.balloon-preview-picture { border-radius: 8px; }
.balloon-preview.card { padding: 0; }
.balloon-chat .balloon-preview { font-family: initial; font-size: initial; }
.balloon-row-button { min-width: 24px; min-height: 24px; padding: 0; margin: -4px 0; }
.balloon-close { opacity: 0; }
row:hover .balloon-close, row:selected .balloon-close, .balloon-close:focus-visible { opacity: 0.7; }
row .balloon-close:hover { opacity: 1; }
.balloon-unread { font-weight: bold; }
.balloon-topic { font-size: smaller; opacity: 0.8; }
.balloon-topic-edit { font-size: smaller; border-radius: 6px; }
.balloon-network-row { margin-top: 6px; }
";

pub enum Backend {
    Irc(Arc<IrcNetwork>),
    Lounge(Arc<LoungeAccount>),
    Matrix(Arc<MatrixAccount>),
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

/// A buffer's comic: the core makes the panels, kept here for the comic view.
pub struct ComicBuf {
    comic: Arc<Comic>,
    pub panels: Rc<RefCell<Vec<Panel>>>,
    made: Arc<Mutex<Vec<(Panel, bool)>>>,
    want_title: Cell<bool>,
}

/// Someone mentioned you.
pub struct Mention {
    pub buffer: u64,
    pub line: Line,
}

/// What reaches the main loop from the core's threads.
enum Event {
    Model(Box<ModelEvent>),
    Lounge(String, LoungeEvent),
    Matrix(String, MatrixEvent),
    Upload(Box<dyn FnOnce() + Send>),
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

struct MatrixToMain(String, async_channel::Sender<Event>);

impl MatrixListener for MatrixToMain {
    fn on_event(&self, e: MatrixEvent) {
        let _ = self.1.send_blocking(Event::Matrix(self.0.clone(), e));
    }
}

/// The core's comic tells about its panels while it is called (on the main loop): kept until
/// the call returns.
struct ComicSink {
    made: Arc<Mutex<Vec<(Panel, bool)>>>,
    session: Arc<Session>,
    buffer: u64,
}

impl ComicListener for ComicSink {
    fn on_panel(&self, panel: Panel, new: bool) {
        self.made
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((panel, new));
    }

    fn is_member(&self, nick: String) -> bool {
        let n = nick.to_lowercase();
        self.session
            .members(self.buffer)
            .iter()
            .any(|m| m.nick.to_lowercase() == n)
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
    /// buffers to show once they are there (asked for before they came): by id, or by
    /// network and buffer name
    pending_open: RefCell<Vec<u64>>,
    pending_names: RefCell<Vec<(String, String)>>,
    started: Cell<bool>,
    css: gtk::CssProvider,
    /// who is typing, per buffer
    pub typing: RefCell<HashMap<u64, Vec<String>>>,
    /// a Matrix account's keys, by its settings id; and those we asked to unlock
    pub security: RefCell<HashMap<String, crate::keys::Security>>,
    pub asked_keys: RefCell<std::collections::HashSet<String>>,
    pub art: Arc<ArtLibrary>,
    pub cast: Arc<Cast>,
    pub renderers: Renderers,
    pub comics: RefCell<HashMap<u64, Rc<ComicBuf>>>,
    replaying: Cell<bool>,
    pub previews: Rc<Previews>,
    pub mentions: RefCell<Vec<Mention>>,
    pub mentions_unseen: Cell<u32>,
    /// Per Matrix account (its config id): the user ids it ignores.
    matrix_ignored: RefCell<HashMap<String, Vec<String>>>,
    /// a mention's line id -> its panel
    pub mention_panels: RefCell<HashMap<u64, u64>>,
    whois_pending: RefCell<HashMap<(u64, String), Instant>>,
    pub bans: RefCell<HashMap<u64, Vec<Ban>>>,
    /// lines of the status networks
    status_lines: RefCell<HashMap<u64, Vec<Line>>>,
    next_status: Cell<u64>,
}

pub fn data_dir() -> std::path::PathBuf {
    if let Ok(d) = std::env::var("SLOPPY_BALLOON_DATA") {
        return d.into();
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(prefix) = exe.parent().and_then(|p| p.parent())
    {
        let d = prefix.join("share/sloppy-balloon");
        if d.join("art").is_dir() {
            return d;
        }
    }
    concat!(env!("CARGO_MANIFEST_DIR"), "/../data").into()
}

impl App {
    pub fn new(gtk: &adw::Application) -> Rc<App> {
        let settings = Settings::open();
        crate::i18n::set_language(&settings.str("language"));
        let (tx, rx) = async_channel::unbounded();
        let session = Session::new(Arc::new(ToMain(tx.clone())));
        let art = ArtLibrary::new(data_dir().join("art").to_string_lossy().into_owned());
        let names = art.names();
        let me = settings.str("my_character");
        let cast = Cast::new(names.clone(), names.contains(&me).then_some(me));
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
            pending_names: RefCell::new(Vec::new()),
            started: Cell::new(false),
            css: gtk::CssProvider::new(),
            typing: RefCell::new(HashMap::new()),
            security: RefCell::new(HashMap::new()),
            asked_keys: RefCell::new(std::collections::HashSet::new()),
            art,
            cast,
            renderers: Renderers::default(),
            comics: RefCell::new(HashMap::new()),
            replaying: Cell::new(false),
            previews: Previews::new(),
            mentions: RefCell::new(Vec::new()),
            mentions_unseen: Cell::new(0),
            matrix_ignored: RefCell::default(),
            mention_panels: RefCell::new(HashMap::new()),
            whois_pending: RefCell::new(HashMap::new()),
            bans: RefCell::new(HashMap::new()),
            status_lines: RefCell::new(HashMap::new()),
            next_status: Cell::new(STATUS_IDS),
        });
        if let Some(d) = gtk::gdk::Display::default() {
            gtk::style_context_add_provider_for_display(
                &d,
                &app.css,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
            gtk::IconTheme::for_display(&d).add_search_path(data_dir().join("icons"));
        }
        app.apply_color_scheme();
        app.update_css();
        let weak = Rc::downgrade(&app);
        glib::spawn_future_local(async move {
            while let Ok(e) = rx.recv().await {
                let Some(app) = weak.upgrade() else { break };
                match e {
                    Event::Model(e) => app.on_model(*e),
                    Event::Lounge(id, e) => app.on_lounge(&id, e),
                    Event::Matrix(id, e) => app.on_matrix(&id, e),
                    Event::Upload(f) => f(),
                }
            }
        });
        let weak = Rc::downgrade(&app);
        crate::preview::set_media_handler(move |buffer, msgid, preview| {
            if let Some(app) = weak.upgrade() {
                app.fetch_media(buffer, msgid, preview);
            }
        });
        let weak = Rc::downgrade(&app);
        adw::StyleManager::default().connect_dark_notify(move |_| {
            if let Some(app) = weak.upgrade() {
                app.restyle();
            }
        });
        app
    }

    pub fn window(&self) -> Option<Rc<Window>> {
        self.win.borrow().clone()
    }

    /// Run f on the main loop (from any thread).
    pub fn sender(&self) -> impl Fn(Box<dyn FnOnce() + Send>) + Send + Sync + 'static {
        let tx = self.tx.clone();
        move |f| {
            let _ = tx.send_blocking(Event::Upload(f));
        }
    }

    /// Connect the networks in the settings (once).
    pub fn start(self: &Rc<Self>) {
        if self.started.replace(true) {
            return;
        }
        if let Some(lb) = self.settings.get("last_buffer").as_array()
            && let [Value::String(net), Value::String(name)] = lb.as_slice()
        {
            self.pending_names
                .borrow_mut()
                .push((net.clone(), name.clone()));
        }
        let nets = self.settings.networks();
        for cfg in &nets {
            self.start_backend(cfg);
        }
        if nets.is_empty() {
            let me = self.clone();
            glib::idle_add_local_once(move || crate::dialogs::network_dialog(&me, None, None));
        }
    }

    fn start_backend(self: &Rc<Self>, cfg: &Map<String, Value>) {
        let s = |k: &str| cfg.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let opt = |k: &str| Some(s(k)).filter(|v| !v.is_empty());
        let flag = |k: &str, d: bool| cfg.get(k).and_then(Value::as_bool).unwrap_or(d);
        let id = s("id");
        let autoconnect = flag("autoconnect", true);
        if s("type") == "lounge" {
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
            self.backends
                .borrow_mut()
                .insert(id.clone(), Backend::Lounge(a.clone()));
            if autoconnect {
                a.connect();
            } else {
                self.lounge_status(&id, &tr("Not connected"), false);
            }
        } else if s("type") == "matrix" {
            let a = MatrixAccount::new(
                self.session.clone(),
                self.matrix_config(cfg),
                Arc::new(MatrixToMain(id.clone(), self.tx.clone())),
            );
            self.backends
                .borrow_mut()
                .insert(id.clone(), Backend::Matrix(a.clone()));
            if let Some(info) = self
                .session
                .networks()
                .into_iter()
                .find(|i| i.id == a.network())
            {
                self.add_net(info, &id);
            }
            if autoconnect {
                a.connect();
            }
        } else {
            let n = IrcNetwork::new(self.session.clone(), self.irc_config(cfg));
            self.backends
                .borrow_mut()
                .insert(id.clone(), Backend::Irc(n.clone()));
            if let Some(info) = self.session.networks().into_iter().find(|i| i.id == n.id()) {
                self.add_net(info, &id);
            }
            if autoconnect {
                n.connect();
            }
        }
    }

    /// A network's connection ends, and it leaves the window.
    fn stop_backend(&self, id: &str) {
        let Some(b) = self.backends.borrow_mut().remove(id) else {
            return;
        };
        match b {
            Backend::Irc(n) => {
                n.disconnect(Some("Sloppy Balloon".into()), false);
                n.remove();
            }
            Backend::Lounge(a) => {
                a.disconnect(false);
                a.remove();
            }
            Backend::Matrix(a) => a.remove(),
        }
        let gone: Vec<u64> = self
            .nets
            .borrow()
            .iter()
            .filter(|(_, n)| n.config_id == id)
            .map(|(k, _)| *k)
            .collect();
        for n in gone {
            self.drop_net(n);
        }
    }

    fn drop_net(&self, network: u64) {
        self.nets.borrow_mut().remove(&network);
        let bufs: Vec<u64> = self
            .bufs
            .borrow()
            .values()
            .filter(|b| b.info.network == network)
            .map(|b| b.info.id)
            .collect();
        for b in &bufs {
            self.bufs.borrow_mut().remove(b);
            self.comics.borrow_mut().remove(b);
            self.status_lines.borrow_mut().remove(b);
        }
        if let Some(w) = self.window() {
            for b in bufs {
                w.drop_page(b);
            }
            w.buffers_changed();
        }
    }

    /// Where a Matrix account keeps its keys and cache.
    pub fn matrix_store(id: &str) -> std::path::PathBuf {
        glib::user_data_dir()
            .join("sloppy-balloon")
            .join("matrix")
            .join(id)
    }

    fn matrix_config(&self, cfg: &Map<String, Value>) -> MatrixConfig {
        let s = |k: &str| cfg.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let id = s("id");
        // the store's passphrase: made once, kept with the other secrets
        let mut passphrase = s("store_passphrase");
        if passphrase.is_empty() {
            passphrase = format!(
                "{}{}",
                glib::uuid_string_random(),
                glib::uuid_string_random()
            );
            let p = passphrase.clone();
            self.settings.edit_network(&id, move |n| {
                n.insert("store_passphrase".into(), p.into());
            });
        }
        MatrixConfig {
            homeserver: s("homeserver"),
            name: s("name"),
            user: s("user"),
            password: s("password"),
            session: s("session"),
            store_dir: Self::matrix_store(&id).to_string_lossy().into(),
            store_passphrase: passphrase,
            device_name: crate::NAME.into(),
        }
    }

    fn irc_config(&self, cfg: &Map<String, Value>) -> IrcConfig {
        let s = |k: &str| cfg.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let opt = |k: &str| Some(s(k)).filter(|v| !v.is_empty());
        let tls = cfg.get("tls").and_then(Value::as_bool).unwrap_or(true);
        let port = cfg
            .get("port")
            .and_then(|p| {
                p.as_u64()
                    .or_else(|| p.as_f64().map(|f| f as u64))
                    .or_else(|| p.as_str().and_then(|s| s.parse().ok()))
            })
            .filter(|p| *p > 0 && *p < 65536)
            .unwrap_or(if tls { 6697 } else { 6667 }) as u16;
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
            ignore: list(cfg.get("ignore").unwrap_or(&Value::Null)),
        }
    }

    /// show_motd or the highlight words changed: the IRC networks hear of it.
    pub fn irc_settings_changed(&self) {
        for (id, b) in self.backends.borrow().iter() {
            if let (Backend::Irc(n), Some(cfg)) = (b, self.settings.network(id)) {
                n.set_config(self.irc_config(&cfg));
            }
        }
    }

    /// The settings id of the backend a core network belongs to.
    fn config_of(&self, network: u64) -> Option<String> {
        self.backends.borrow().iter().find_map(|(id, b)| match b {
            Backend::Irc(n) if n.id() == network => Some(id.clone()),
            Backend::Lounge(a) if a.networks().contains(&network) => Some(id.clone()),
            Backend::Matrix(a) if a.network() == network => Some(id.clone()),
            _ => None,
        })
    }

    fn backend_of<R>(&self, network: u64, f: impl FnOnce(&Backend) -> R) -> Option<R> {
        let id = self
            .nets
            .borrow()
            .get(&network)
            .map(|n| n.config_id.clone())?;
        self.backends.borrow().get(&id).map(f)
    }

    /// An IRC network of our own (not through The Lounge, not Matrix).
    pub fn is_irc(&self, network: u64) -> bool {
        self.backend_of(network, |b| matches!(b, Backend::Irc(_)))
            .unwrap_or(false)
    }

    pub fn is_matrix(&self, network: u64) -> bool {
        self.backend_of(network, |b| matches!(b, Backend::Matrix(_)))
            .unwrap_or(false)
    }

    pub fn is_lounge(&self, network: u64) -> bool {
        self.backend_of(network, |b| matches!(b, Backend::Lounge(_)))
            .unwrap_or(false)
    }

    pub fn network_of(&self, buffer: u64) -> Option<u64> {
        self.bufs.borrow().get(&buffer).map(|b| b.info.network)
    }

    pub fn server_of(&self, network: u64) -> Option<u64> {
        self.nets.borrow().get(&network).map(|n| n.info.server)
    }

    pub fn kind_of(&self, buffer: u64) -> Option<BufferKind> {
        self.bufs.borrow().get(&buffer).map(|b| b.info.kind)
    }

    pub fn name_of(&self, buffer: u64) -> String {
        self.bufs
            .borrow()
            .get(&buffer)
            .map(|b| b.info.name.clone())
            .unwrap_or_default()
    }

    /// What to call a buffer: its title (a Matrix room's name), else its name.
    pub fn title_of(&self, buffer: u64) -> String {
        self.bufs
            .borrow()
            .get(&buffer)
            .map(|b| {
                if b.info.title.is_empty() {
                    b.info.name.clone()
                } else {
                    b.info.title.clone()
                }
            })
            .unwrap_or_default()
    }

    pub fn net_name(&self, network: u64) -> String {
        self.nets
            .borrow()
            .get(&network)
            .map(|n| n.info.name.clone())
            .unwrap_or_default()
    }

    pub fn my_nick(&self, network: u64) -> String {
        self.nets
            .borrow()
            .get(&network)
            .map(|n| n.info.nick.clone())
            .unwrap_or_default()
    }

    /// What the sidebar calls a buffer: a network's name for its server window.
    pub fn label(&self, buffer: u64) -> String {
        let bufs = self.bufs.borrow();
        let Some(b) = bufs.get(&buffer) else {
            return String::new();
        };
        if b.info.kind == BufferKind::Server {
            self.net_name(b.info.network)
        } else if !b.info.title.is_empty() {
            b.info.title.clone()
        } else {
            b.info.name.clone()
        }
    }

    pub fn isupport(&self, network: u64) -> Option<Arc<ISupport>> {
        self.session.isupport(network)
    }

    /// nick as the network compares it.
    pub fn lower(&self, network: u64, nick: &str) -> String {
        self.isupport(network)
            .map_or_else(|| nick.to_lowercase(), |i| i.lower(nick.to_string()))
    }

    pub fn is_self(&self, network: u64, nick: &str) -> bool {
        self.lower(network, nick) == self.lower(network, &self.my_nick(network))
    }

    fn add_net(&self, info: NetworkInfo, config_id: &str) {
        let w = status_words(info.status.clone(), language());
        let id = info.id;
        if !info.nick.is_empty() {
            self.cast.add_self_nick(info.nick.to_lowercase());
        }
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
        // a The Lounge account's status network goes when its first real one comes
        let status: Vec<u64> = self
            .nets
            .borrow()
            .iter()
            .filter(|(k, n)| **k >= STATUS_IDS && n.config_id == config_id)
            .map(|(k, _)| *k)
            .collect();
        for s in status {
            self.drop_net(s);
        }
        if let Some(w) = self.window() {
            w.buffers_changed();
        }
    }

    fn add_buf(&self, info: BufferInfo) {
        let id = info.id;
        if self.bufs.borrow().contains_key(&id) {
            return;
        }
        if info.kind != BufferKind::Server && id < STATUS_IDS {
            let made = Arc::new(Mutex::new(Vec::new()));
            let sink = ComicSink {
                made: made.clone(),
                session: self.session.clone(),
                buffer: id,
            };
            let (font, size) = self.comic_font();
            let comic = Comic::new(
                self.cast.clone(),
                self.art.clone(),
                font,
                size,
                self.settings.bool("extra_rules"),
                Arc::new(sink),
            );
            self.comics.borrow_mut().insert(
                id,
                Rc::new(ComicBuf {
                    comic,
                    panels: Rc::default(),
                    made,
                    want_title: Cell::new(false),
                }),
            );
        }
        let (unread, highlights) = (info.unread, info.highlights);
        let key = (self.net_name(info.network), info.name.to_lowercase());
        self.bufs.borrow_mut().insert(
            id,
            Buf {
                info,
                unread,
                highlights,
            },
        );
        let wanted = self
            .pending_names
            .borrow()
            .iter()
            .any(|(n, b)| *n == key.0 && b.to_lowercase() == key.1);
        if wanted {
            self.pending_names
                .borrow_mut()
                .retain(|(n, b)| !(*n == key.0 && b.to_lowercase() == key.1));
            if let Some(w) = self.window() {
                glib::idle_add_local_once(move || w.show_buffer(Some(id)));
            }
        }
    }

    fn comic_font(&self) -> (String, f64) {
        let mut font = self.settings.str("comic_font");
        if font.is_empty() {
            font = "Comic Relief".into();
        }
        (
            font,
            self.settings
                .get("comic_font_size")
                .as_f64()
                .unwrap_or(11.0),
        )
    }

    /// The lines of a buffer, oldest first.
    pub fn lines(&self, buffer: u64, count: u32) -> Vec<Line> {
        if buffer >= STATUS_IDS {
            let s = self.status_lines.borrow();
            let l = s.get(&buffer).cloned().unwrap_or_default();
            let skip = l.len().saturating_sub(count as usize);
            return l.into_iter().skip(skip).collect();
        }
        let lines = self.session.lines(buffer, count);
        match self.ignore_filter(buffer) {
            Some(hide) => lines.into_iter().filter(|l| !hide(l)).collect(),
            None => lines,
        }
    }

    /// What hides, in buffer, what people the user ignores said (none: nobody is ignored).
    fn ignore_filter(&self, buffer: u64) -> Option<Box<dyn Fn(&Line) -> bool>> {
        let network = self.network_of(buffer)?;
        let id = self.config_id_of(network)?;
        let said = |l: &Line| {
            !l.own
                && matches!(
                    l.kind,
                    LineKind::Privmsg | LineKind::Action | LineKind::Notice
                )
        };
        if self.is_matrix(network) {
            let users = self
                .matrix_ignored
                .borrow()
                .get(&id)
                .cloned()
                .unwrap_or_default();
            if users.is_empty() {
                return None;
            }
            return Some(Box::new(move |l| {
                said(l) && l.tags.get("account").is_some_and(|a| users.contains(a))
            }));
        }
        if !self.is_irc(network) {
            return None;
        }
        let masks = list(
            self.settings
                .network(&id)?
                .get("ignore")
                .unwrap_or(&Value::Null),
        );
        if masks.is_empty() {
            return None;
        }
        let isup = self.isupport(network);
        let lower = move |t: &str| match &isup {
            Some(i) => i.lower(t.to_string()),
            None => t.to_lowercase(),
        };
        let hosts: HashMap<String, String> = self
            .session
            .members(buffer)
            .into_iter()
            .filter_map(|m| Some((lower(&m.nick), m.host?)))
            .collect();
        Some(Box::new(move |l| {
            if !said(l) {
                return false;
            }
            let host = hosts.get(&lower(&l.nick)).map_or("*@*", |h| h.as_str());
            balloon_core::ignore::ignored(&masks, &format!("{}!{host}", l.nick), &lower)
        }))
    }

    /// Who is ignored on network changed: its windows and comics again, without them.
    fn ignoring_changed(&self, network: u64) {
        crate::ignored::changed(network);
        let win = self.window();
        for b in self.session.buffers(network) {
            self.replay(b.id);
            if let Some(w) = &win {
                w.buffer_rewritten(b.id);
            }
        }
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
                if !network.nick.is_empty() {
                    self.cast.add_self_nick(network.nick.to_lowercase());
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
            ModelEvent::NetworkRemoved { network } => self.drop_net(network),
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
                let mut retitled = false;
                if let Some(b) = self.bufs.borrow_mut().get_mut(&id) {
                    retitled = !b.info.title.is_empty() && b.info.title != buffer.title;
                    // also a new group or title (Matrix): the order changes
                    renamed = b.info.name != buffer.name
                        || b.info.joined != buffer.joined
                        || b.info.group != buffer.group
                        || b.info.title != buffer.title;
                    if buffer.muted == Some(true) {
                        b.unread = 0;
                    }
                    b.info = buffer;
                } else {
                    if !self.nets.borrow().contains_key(&buffer.network) {
                        return;
                    }
                    self.add_buf(buffer);
                    renamed = true;
                }
                // a room's new name: its comic's title panel too
                if retitled && self.comics.borrow().contains_key(&id) {
                    self.replay(id);
                    if let Some(w) = &win {
                        w.buffer_rewritten(id);
                    }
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
                self.comics.borrow_mut().remove(&buffer);
                if let Some(win) = win {
                    win.drop_page(buffer);
                    win.buffers_changed();
                }
            }
            ModelEvent::LineAdded { buffer, line } => self.on_line(buffer, line),
            ModelEvent::Cleared { buffer } => {
                if let Some(c) = self.comics.borrow().get(&buffer) {
                    c.comic.clear();
                    c.panels.borrow_mut().clear();
                    c.made.lock().unwrap_or_else(|e| e.into_inner()).clear();
                }
                if let Some(win) = win {
                    win.buffer_cleared(buffer);
                }
            }
            ModelEvent::MembersReset { buffer, .. }
            | ModelEvent::MemberChanged { buffer, .. }
            | ModelEvent::MemberRemoved { buffer, .. }
            | ModelEvent::MemberRenamed { buffer, .. } => {
                let want = self
                    .comics
                    .borrow()
                    .get(&buffer)
                    .is_some_and(|c| c.want_title.replace(false));
                if want {
                    self.title_panel(buffer);
                }
                if let Some(win) = win {
                    win.members_changed(buffer);
                }
            }
            ModelEvent::NickChanged { old, new, .. } => self.cast.rename(old, new),
            ModelEvent::UserHost {
                network,
                nick,
                host,
            } => {
                if let Some(win) = win {
                    win.user_host(network, &nick, &host);
                }
            }
            ModelEvent::Whois { network, info } => self.on_whois(network, info),
            ModelEvent::Channels { network, channels } => {
                crate::channels::came(network, channels);
            }
            ModelEvent::Bans { buffer, bans } => {
                self.bans.borrow_mut().insert(buffer, bans);
                if let Some(win) = win {
                    win.bans_came(buffer);
                }
            }
            ModelEvent::WantOpen { buffer } => self.want_open(buffer),
            ModelEvent::Welcome { network } => self.on_welcome(network),
            ModelEvent::Joined { buffer } => {
                if let Some(c) = self.comics.borrow().get(&buffer) {
                    c.want_title.set(true);
                }
            }
            ModelEvent::HistoryBegin { buffer } => {
                if self.kind_of(buffer) == Some(BufferKind::Channel) {
                    self.title_panel(buffer);
                }
            }
            ModelEvent::HistoryEnd { .. } => {}
            ModelEvent::Rewritten { buffer } => {
                self.replay(buffer);
                if let Some(w) = &win {
                    w.buffer_rewritten(buffer);
                }
            }
            // Matrix: edits, reactions, deletions; who is typing (shown in a later step)
            ModelEvent::LineChanged { buffer, line } => {
                if let Some(w) = &win {
                    w.line_changed(buffer, &line);
                }
                if let Some(c) = self.comics.borrow().get(&buffer).cloned() {
                    let text = if line.code == "undecryptable" {
                        line_words(line.clone(), String::new(), language()).unwrap_or_default()
                    } else {
                        line.text.clone()
                    };
                    c.comic.update(
                        line.id.to_string(),
                        text,
                        line.edited,
                        line.deleted,
                        stickers(&line),
                        line.reply
                            .as_ref()
                            .filter(|q| !q.text.is_empty())
                            .map(quote_of)
                            .unwrap_or_default(),
                        thread_sticker(&line),
                    );
                }
                self.drain_comic(buffer);
            }
            ModelEvent::Typing { buffer, nicks } => {
                if let Some(w) = &win
                    && w.current() == Some(buffer)
                {
                    w.show_typing(&nicks);
                }
                self.typing.borrow_mut().insert(buffer, nicks);
            }
        }
    }

    fn on_line(self: &Rc<Self>, buffer: u64, line: Line) {
        if self.ignore_filter(buffer).is_some_and(|hide| hide(&line)) {
            return;
        }
        let win = self.window();
        if let Some(w) = &win {
            w.line_added(buffer, &line);
        }
        let name = self.title_of(buffer);
        let Some(text) = line_words(line.clone(), name, language()) else {
            return;
        };
        if !self.replaying.get() {
            self.comic_line(buffer, &line, &text);
        }
        if self.settings.bool("logging") && !line.history {
            self.log(buffer, &line, &text);
        }
        let talk = matches!(
            line.kind,
            LineKind::Privmsg | LineKind::Action | LineKind::Notice
        );
        let shown = win.as_ref().is_some_and(|w| w.current() == Some(buffer));
        let visible = shown && win.as_ref().is_some_and(|w| w.win.is_active());
        if line.highlight && !line.own && talk {
            self.mention(buffer, &line, visible);
        }
        if line.history || !talk || line.own {
            return;
        }
        let muted = self.is_muted(buffer);
        let query = self.kind_of(buffer) == Some(BufferKind::Query);
        let hl = line.highlight || (query && line.kind != LineKind::Notice && !muted);
        if !shown && (hl || !muted) {
            if let Some(b) = self.bufs.borrow_mut().get_mut(&buffer) {
                b.unread += 1;
                if hl {
                    b.highlights += 1;
                }
            }
            if let Some(w) = &win {
                w.buffer_changed(buffer);
            }
        }
        if !visible
            && hl
            && ((line.highlight && self.settings.bool("notifications"))
                || (query && self.settings.bool("notify_queries")))
        {
            self.notify(buffer, &line);
        }
    }

    // ------------------------------------------------------------ comics

    fn comic_line(&self, buffer: u64, line: &Line, text: &str) {
        let Some(c) = self.comics.borrow().get(&buffer).cloned() else {
            return;
        };
        let comic = &c.comic;
        let when = line.time;
        match line.kind {
            LineKind::Privmsg | LineKind::Action => {
                if line.kind == LineKind::Privmsg
                    && let Some(name) = appears_as(&line.text)
                {
                    if let Some(got) = self.cast.set_look(line.nick.clone(), name) {
                        self.relook(&line.nick, &got);
                        if !line.own {
                            comic.event(
                                trf(
                                    "{nick} appears as {name}",
                                    &[("nick", &line.nick), ("name", &capitalize(&got))],
                                ),
                                when,
                            );
                        }
                    }
                } else {
                    // a deleted or undecryptable message still gets its balloon, scribbled
                    // out or saying so; the balloons know their line (by id) to change later
                    let said = if line.deleted {
                        "xxxxxxxxxxxx".to_string()
                    } else if line.code == "undecryptable" {
                        text.to_string()
                    } else {
                        line.text.clone()
                    };
                    let (to, quote) = match line.reply.as_ref().filter(|q| !q.text.is_empty()) {
                        Some(q) => (q.nick.clone(), quote_of(q)),
                        None => (String::new(), String::new()),
                    };
                    comic.say_line(
                        line.nick.clone(),
                        said,
                        line.kind == LineKind::Action,
                        when,
                        line.highlight,
                        line.id.to_string(),
                        to,
                        quote,
                    );
                    if line.edited
                        || line.deleted
                        || !line.reactions.is_empty()
                        || line.thread_replies > 0
                    {
                        comic.update(
                            line.id.to_string(),
                            line.text.clone(),
                            line.edited,
                            line.deleted,
                            stickers(line),
                            String::new(),
                            thread_sticker(line),
                        );
                    }
                    self.drain_comic(buffer);
                    if line.highlight
                        && let Some(p) = c.panels.borrow().last()
                    {
                        self.mention_panels.borrow_mut().insert(line.id, p.seq);
                    }
                    // through our own server: no other site learns of it, so always
                    if shows_picture(line) {
                        comic.image(
                            line.nick.clone(),
                            crate::preview::media_url(buffer, &line.msgid),
                            when,
                        );
                    }
                    if self.settings.bool("image_previews") {
                        for (_a, _b, url) in
                            find_urls(&strip(line.text.clone())).into_iter().take(3)
                        {
                            if is_image_url(&url) {
                                comic.image(line.nick.clone(), url, when);
                            }
                        }
                    }
                }
            }
            LineKind::Notice if !line.nick.is_empty() => {
                let t = if line.text.starts_with('(') {
                    line.text.clone()
                } else {
                    format!("({})", line.text)
                };
                comic.say(line.nick.clone(), t, false, when, false);
            }
            LineKind::Join | LineKind::Part | LineKind::Quit | LineKind::Nick => {
                if self.settings.str("joins") != "hide"
                    && !(line.own && line.kind == LineKind::Join)
                {
                    comic.event(text.to_string(), when);
                }
            }
            LineKind::Kick | LineKind::Topic => comic.event(text.to_string(), when),
            _ => {}
        }
        self.drain_comic(buffer);
    }

    /// The panels the core made or changed in the last call: into the list, and shown.
    fn drain_comic(&self, buffer: u64) {
        let Some(c) = self.comics.borrow().get(&buffer).cloned() else {
            return;
        };
        let made: Vec<(Panel, bool)> =
            std::mem::take(&mut *c.made.lock().unwrap_or_else(|e| e.into_inner()));
        if made.is_empty() {
            return;
        }
        let mut any_new = false;
        {
            let mut panels = c.panels.borrow_mut();
            for (p, new) in made {
                if new || panels.is_empty() {
                    panels.push(p);
                    any_new = true;
                    if panels.len() > balloon_core::comic::engine::MAX_PANELS {
                        panels.remove(0);
                    }
                } else if let Some(old) = panels.iter_mut().rev().find(|o| o.seq == p.seq) {
                    *old = p;
                } else {
                    panels.push(p);
                    any_new = true;
                }
            }
        }
        if !self.replaying.get()
            && let Some(w) = self.window()
        {
            w.panel_changed(buffer, any_new);
        }
    }

    fn title_panel(&self, buffer: u64) {
        let Some(c) = self.comics.borrow().get(&buffer).cloned() else {
            return;
        };
        let Some(network) = self.network_of(buffer) else {
            return;
        };
        let me = self.my_nick(network);
        let isup = self.isupport(network);
        let mut members = self.session.members(buffer);
        members.sort_by_cached_key(|m| {
            (
                isup.as_ref().map_or(99, |i| i.rank(m.prefix.clone())),
                m.nick.to_lowercase(),
            )
        });
        let mut nicks = vec![me.clone()];
        nicks.extend(
            members
                .into_iter()
                .map(|m| m.nick)
                .filter(|n| !self.is_self(network, n)),
        );
        c.comic.title(self.title_of(buffer), nicks, 0.0);
        self.drain_comic(buffer);
    }

    /// A buffer's comic made again from its lines (the settings for it changed).
    fn replay(&self, buffer: u64) {
        let Some(c) = self.comics.borrow().get(&buffer).cloned() else {
            return;
        };
        let (font, size) = self.comic_font();
        c.comic.set_font(font, size);
        c.comic.set_extra_rules(self.settings.bool("extra_rules"));
        c.comic.clear();
        c.made.lock().unwrap_or_else(|e| e.into_inner()).clear();
        c.panels.borrow_mut().clear();
        self.replaying.set(true);
        if self.kind_of(buffer) == Some(BufferKind::Channel) {
            self.title_panel(buffer);
        }
        let name = self.title_of(buffer);
        for line in self.lines(buffer, 3000) {
            if let Some(text) = line_words(line.clone(), name.clone(), language()) {
                self.comic_line(buffer, &line, &text);
            }
        }
        self.replaying.set(false);
    }

    /// All comics again (the lettering, the rules or the pictures changed).
    pub fn rebuild_comics(&self) {
        self.renderers.clear();
        let ids: Vec<u64> = self.comics.borrow().keys().copied().collect();
        for b in ids {
            self.replay(b);
        }
        if let Some(w) = self.window() {
            w.restyle();
        }
    }

    fn relook(&self, nick: &str, look: &str) {
        for c in self.comics.borrow().values() {
            c.comic.relook(nick.to_string(), look.to_string());
        }
        let ids: Vec<u64> = self.comics.borrow().keys().copied().collect();
        for b in ids {
            self.drain_comic(b);
        }
        if let Some(w) = self.window() {
            w.members_refresh();
        }
    }

    pub fn renderer_for(&self, buffer: u64) -> Arc<ComicRenderer> {
        self.renderers.get(self, Some(self.background_of(buffer)))
    }

    /// For an image panel: the picture (None, and true while it loads).
    pub fn picture(&self, buffer: u64, url: &str) -> (Option<Arc<Picture>>, bool) {
        match self.previews.cached(url, false) {
            Some(Some(s)) => (s.picture.clone(), false),
            Some(None) => (None, false),
            None => {
                let app = self.window().and_then(|w| w.app());
                let u = url.to_string();
                self.previews.get(url, false, move |_| {
                    let Some(app) = app else { return };
                    if let Some(c) = app.comics.borrow().get(&buffer) {
                        for p in c.panels.borrow_mut().iter_mut().filter(|p| p.url == u) {
                            p.rev += 1;
                        }
                    }
                    if let Some(w) = app.window() {
                        w.panel_changed(buffer, false);
                    }
                });
                (None, true)
            }
        }
    }

    pub fn comic_dark(&self) -> bool {
        match self.settings.str("comic_dark").as_str() {
            "dark" => true,
            "light" => false,
            _ => adw::StyleManager::default().is_dark(),
        }
    }

    // ------------------------------------------------------------ The Lounge

    fn on_matrix(self: &Rc<Self>, id: &str, e: MatrixEvent) {
        match e {
            // logged in, or the tokens renewed: keep the session, forget the password
            MatrixEvent::Session { session, .. } => {
                self.settings.edit_network(id, |n| {
                    n.insert("session".into(), session.into());
                    n.insert("password".into(), "".into());
                });
            }
            MatrixEvent::LoginFailed { message } => {
                eprintln!("[{id}] Matrix login: {message}");
                let (me, id2) = (self.clone(), id.to_string());
                glib::idle_add_local_once(move || crate::dialogs::lounge_login(&me, &id2));
            }
            MatrixEvent::Error { message } => eprintln!("[{id}] Matrix: {message}"),
            MatrixEvent::OpenUrl { url } => {
                let win = self.window();
                gtk::UriLauncher::new(&url).launch(
                    win.as_ref().map(|w| &w.win),
                    gio::Cancellable::NONE,
                    |_| {},
                );
                if let Some(w) = win {
                    w.toasts
                        .add_toast(adw::Toast::new(&tr("Log in in your browser to go on")));
                }
            }
            MatrixEvent::Security { recovery, verified } => {
                // the first news after connecting: our character into our profile
                if !self.security.borrow().contains_key(id)
                    && let Some(Backend::Matrix(a)) = self.backends.borrow().get(id)
                {
                    a.set_character(self.settings.str("my_character"));
                }
                crate::keys::security_changed(
                    self,
                    id,
                    crate::keys::Security { recovery, verified },
                );
            }
            MatrixEvent::RecoveryKey { key } => crate::keys::show_key(self, &key),
            MatrixEvent::Appears {
                nick, character, ..
            } => {
                let mine = self
                    .nets
                    .borrow()
                    .values()
                    .any(|n| n.config_id == id && n.info.nick == nick);
                if !mine
                    && self.art.names().contains(&character)
                    && let Some(got) = self.cast.set_look(nick.clone(), character)
                {
                    self.relook(&nick, &got);
                }
            }
            MatrixEvent::FileSent {
                buffer,
                name,
                error,
            } => {
                if std::env::var("SLOPPY_BALLOON_UPLOAD").is_ok() {
                    eprintln!(
                        "upload: {name} sent{}",
                        if error.is_empty() {
                            String::new()
                        } else {
                            format!(": {error}")
                        }
                    );
                }
                if let Some(w) = self.window() {
                    crate::dialogs::file_sent(&w, buffer, &name, &error);
                }
            }
            MatrixEvent::Media {
                buffer,
                msgid,
                preview,
                data,
                mime,
                name,
                error,
            } => {
                if !error.is_empty() {
                    eprintln!("[{id}] Matrix file {msgid}: {error}");
                }
                if preview {
                    let url = crate::preview::media_url(buffer, &msgid);
                    let ok = error.is_empty() && !data.is_empty();
                    self.previews.got_media(&url, ok.then_some(data));
                } else {
                    crate::message::media_got(self, buffer, &msgid, &name, &mime, data, &error);
                }
            }
            MatrixEvent::Ignored { users } => {
                let changed = self.matrix_ignored.borrow().get(id) != Some(&users);
                self.matrix_ignored
                    .borrow_mut()
                    .insert(id.to_string(), users);
                let net = self
                    .nets
                    .borrow()
                    .iter()
                    .find(|(_, n)| n.config_id == id)
                    .map(|(k, _)| *k);
                if changed && let Some(net) = net {
                    self.ignoring_changed(net);
                }
            }
            MatrixEvent::RoomsFound {
                search,
                rooms,
                error,
            } => crate::rooms::found(id, &search, &rooms, &error),
            MatrixEvent::Invited {
                buffer,
                room,
                inviter,
                direct,
            } => {
                if let Some(w) = self.window() {
                    w.buffer_changed(buffer);
                }
                let active = self.window().is_some_and(|w| w.win.is_active());
                let want = if direct {
                    self.settings.bool("notify_queries")
                } else {
                    self.settings.bool("notifications")
                };
                if !active && want {
                    let n = gio::Notification::new(&trf(
                        "{nick} invites you to {room}",
                        &[("nick", &inviter), ("room", &room)],
                    ));
                    let net = self
                        .network_of(buffer)
                        .map(|n| self.net_name(n))
                        .unwrap_or_default();
                    n.set_default_action_and_target_value(
                        "app.show-buffer",
                        Some(&format!("{net}\n{}", self.name_of(buffer)).to_variant()),
                    );
                    self.gtk.send_notification(
                        Some(&format!("invite-{}", self.notification_id(buffer))),
                        &n,
                    );
                }
            }
            MatrixEvent::CharacterSaved { saved } => {
                // the server keeps no such field: say it in the room shown instead
                if !saved
                    && let Some(b) = self.window().and_then(|w| w.current())
                    && self
                        .network_of(b)
                        .and_then(|n| self.config_id_of(n))
                        .as_deref()
                        == Some(id)
                    && self.kind_of(b) != Some(BufferKind::Server)
                {
                    let name = self.settings.str("my_character");
                    self.say(b, &format!("# Appears as {}.", name.to_uppercase()));
                }
            }
            MatrixEvent::Verification {
                flow,
                user,
                device,
                state,
                emojis,
                reason,
            } => {
                crate::keys::verification(self, id, &flow, &user, &device, &state, &emojis, &reason)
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
            LoungeEvent::Trace { text } => {
                eprintln!("[{id}] {text}");
                return;
            }
            LoungeEvent::Connecting { .. } => (tr("Connecting to The Lounge…"), false),
            LoungeEvent::LoggingIn => (tr("Logging in to The Lounge…"), false),
            LoungeEvent::BadAddress { url } => (trf("Invalid address: {u}", &[("u", &url)]), true),
            LoungeEvent::ConnectFailed { message } => (
                trf("Cannot reach The Lounge: {e}", &[("e", &message)]),
                true,
            ),
            LoungeEvent::LoginFailed => {
                let (me, id2) = (self.clone(), id.to_string());
                glib::idle_add_local_once(move || crate::dialogs::lounge_login(&me, &id2));
                (
                    tr("Login to The Lounge failed: check user name and password"),
                    true,
                )
            }
            LoungeEvent::Refused => (tr("The Lounge refused the connection"), true),
            LoungeEvent::SignedOut => (tr("Signed out of The Lounge"), true),
            LoungeEvent::Lost { .. } => (tr("Connection to The Lounge lost"), true),
            _ => return,
        };
        self.lounge_status(id, &text, error);
    }

    /// How a The Lounge account is doing: on its networks, or on a status network of its own
    /// while it has none.
    fn lounge_status(&self, id: &str, text: &str, error: bool) {
        let Some(Backend::Lounge(a)) = self.backends.borrow().get(id).map(|b| match b {
            Backend::Lounge(a) => Backend::Lounge(a.clone()),
            Backend::Irc(n) => Backend::Irc(n.clone()),
            Backend::Matrix(a) => Backend::Matrix(a.clone()),
        }) else {
            return;
        };
        let real = a.networks();
        if !real.is_empty() {
            let on = a.is_logged_in();
            for n in &real {
                if let Some(net) = self.nets.borrow_mut().get_mut(n) {
                    net.connected = on && a.is_online(*n);
                    net.status = text.to_string();
                }
            }
            if let Some(w) = self.window() {
                for n in real {
                    w.network_changed(n);
                }
            }
            return;
        }
        let existing = self
            .nets
            .borrow()
            .iter()
            .find(|(k, n)| **k >= STATUS_IDS && n.config_id == id)
            .map(|(k, _)| *k);
        let net = existing.unwrap_or_else(|| {
            let net = self.next_status.get();
            self.next_status.set(net + 2);
            let server = net + 1;
            let name = self
                .settings
                .network(id)
                .and_then(|c| c.get("name").and_then(Value::as_str).map(String::from))
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| "The Lounge".into());
            let info = NetworkInfo {
                id: net,
                name: name.clone(),
                nick: String::new(),
                status: NetStatus::Disconnected,
                server,
            };
            self.nets.borrow_mut().insert(
                net,
                Net {
                    info,
                    config_id: id.into(),
                    connected: false,
                    status: String::new(),
                },
            );
            let b = BufferInfo {
                id: server,
                network: net,
                name,
                kind: BufferKind::Server,
                joined: false,
                topic: String::new(),
                topic_by: String::new(),
                muted: None,
                unread: 0,
                highlights: 0,
                title: String::new(),
                group: String::new(),
                encrypted: false,
            };
            self.bufs.borrow_mut().insert(
                server,
                Buf {
                    info: b,
                    unread: 0,
                    highlights: 0,
                },
            );
            if let Some(w) = self.window() {
                w.buffers_changed();
            }
            net
        });
        if let Some(n) = self.nets.borrow_mut().get_mut(&net) {
            n.status = text.to_string();
        }
        let server = net + 1;
        let kind = if error {
            LineKind::Error
        } else {
            LineKind::Info
        };
        let mut line = Line::new(kind, "", text);
        line.time = glib::real_time() as f64 / 1e6;
        line.id = self.next_status.get() << 20
            | self.status_lines.borrow().get(&server).map_or(0, Vec::len) as u64;
        self.status_lines
            .borrow_mut()
            .entry(server)
            .or_default()
            .push(line.clone());
        if let Some(w) = self.window() {
            w.network_changed(net);
            w.line_added(server, &line);
        }
    }

    // ------------------------------------------------------------ mentions, notifications, logs

    fn mention(&self, buffer: u64, line: &Line, visible: bool) {
        let mut m = self.mentions.borrow_mut();
        if m.iter().any(|x| {
            x.buffer == buffer
                && x.line.time == line.time
                && x.line.nick == line.nick
                && x.line.text == line.text
        }) {
            return;
        }
        m.push(Mention {
            buffer,
            line: line.clone(),
        });
        let n = m.len();
        if n > MAX_MENTIONS {
            m.drain(..n - MAX_MENTIONS);
        }
        drop(m);
        if !visible && !line.history {
            self.mentions_unseen.set(self.mentions_unseen.get() + 1);
        }
        if let Some(w) = self.window() {
            w.mentions_changed();
        }
    }

    pub fn clear_mentions(&self) {
        self.mentions.borrow_mut().clear();
        self.mentions_unseen.set(0);
        if let Some(w) = self.window() {
            w.mentions_changed();
        }
    }

    fn notification_id(&self, buffer: u64) -> String {
        let net = self
            .network_of(buffer)
            .map(|n| self.net_name(n))
            .unwrap_or_default();
        let esc = |s: &str| glib::Uri::escape_string(s, None, false).to_string();
        format!(
            "msg-{}-{}",
            esc(&net),
            esc(&self.name_of(buffer).to_lowercase())
        )
    }

    fn notify(&self, buffer: u64, line: &Line) {
        let query = self.kind_of(buffer) == Some(BufferKind::Query);
        let title = if query {
            line.nick.clone()
        } else {
            format!("{} — {}", line.nick, self.title_of(buffer))
        };
        let n = gio::Notification::new(&title);
        n.set_body(Some(
            &strip(line.text.clone())
                .chars()
                .take(300)
                .collect::<String>(),
        ));
        // names, not ids: a click must still work after a restart
        let net = self
            .network_of(buffer)
            .map(|n| self.net_name(n))
            .unwrap_or_default();
        n.set_default_action_and_target_value(
            "app.show-buffer",
            Some(&format!("{net}\n{}", self.name_of(buffer)).to_variant()),
        );
        n.set_priority(gio::NotificationPriority::High);
        self.gtk
            .send_notification(Some(&self.notification_id(buffer)), &n);
    }

    /// The user looks at buffer: its notification can go.
    pub fn seen(&self, buffer: u64) {
        self.gtk
            .withdraw_notification(&self.notification_id(buffer));
    }

    /// The notification's show-buffer action: "network\nbuffer".
    pub fn show_by_name(&self, target: &str) {
        let (net, name) = target.split_once('\n').unwrap_or((target, ""));
        let found = self
            .bufs
            .borrow()
            .values()
            .find(|b| {
                self.net_name(b.info.network) == net
                    && b.info.name.to_lowercase() == name.to_lowercase()
            })
            .map(|b| b.info.id);
        if let (Some(b), Some(w)) = (found, self.window()) {
            w.show_buffer(Some(b));
            w.win.present();
        }
    }

    fn log(&self, buffer: u64, line: &Line, text: &str) {
        let safe = |s: &str| -> String {
            let s: String = s
                .chars()
                .map(|c| {
                    if c.is_alphanumeric() || "#-_.+".contains(c) {
                        c
                    } else {
                        '_'
                    }
                })
                .take(80)
                .collect();
            if s.is_empty() { "_".into() } else { s }
        };
        let Some(network) = self.network_of(buffer) else {
            return;
        };
        let dir = glib::user_data_dir()
            .join("sloppy-balloon/logs")
            .join(safe(&self.net_name(network)));
        let ts = glib::DateTime::from_unix_local(line.time as i64)
            .ok()
            .and_then(|d| d.format("%Y-%m-%d %H:%M:%S").ok())
            .unwrap_or_default();
        let t = strip(text.to_string());
        let out = match line.kind {
            LineKind::Privmsg => format!("{ts} <{}> {t}\n", line.nick),
            LineKind::Action => format!("{ts} * {} {t}\n", line.nick),
            LineKind::Notice => format!("{ts} -{}- {t}\n", line.nick),
            _ => format!("{ts} -- {t}\n"),
        };
        let _ = std::fs::create_dir_all(&dir).and_then(|_| {
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(dir.join(format!("{}.log", safe(&self.name_of(buffer)))))
                .and_then(|mut f| f.write_all(out.as_bytes()))
        });
    }

    // ------------------------------------------------------------ whois

    fn on_whois(&self, network: u64, info: WhoisInfo) {
        let key = (network, self.lower(network, &info.nick));
        let asked = self
            .whois_pending
            .borrow_mut()
            .remove(&key)
            .is_some_and(|t| t.elapsed().as_secs() < 30);
        let Some(w) = self.window() else { return };
        if !asked {
            return;
        }
        if info.error {
            w.toast(&trf(
                "There is nobody called {nick} on {net}",
                &[("nick", &info.nick), ("net", &self.net_name(network))],
            ));
            return;
        }
        crate::dialogs::whois(&w, network, &info);
    }

    // ------------------------------------------------------------ settings of buffers

    pub fn key_of(&self, buffer: u64) -> String {
        let net = self
            .network_of(buffer)
            .map(|n| self.net_name(n))
            .unwrap_or_default();
        format!("{net}/{}", self.name_of(buffer)).to_lowercase()
    }

    pub fn is_muted(&self, buffer: u64) -> bool {
        if let Some(m) = self.bufs.borrow().get(&buffer).and_then(|b| b.info.muted) {
            return m;
        }
        let key = self.key_of(buffer);
        self.settings
            .get("muted")
            .as_array()
            .is_some_and(|a| a.iter().any(|k| k.as_str() == Some(&key)))
    }

    /// Muted: new messages give no count and no bold name; mentions still do.
    pub fn set_muted(&self, buffer: u64, on: bool) {
        let key = self.key_of(buffer);
        let mut keys: Vec<Value> = self
            .settings
            .get("muted")
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|k| k.as_str() != Some(&key))
            .collect();
        if on {
            keys.push(key.into());
        }
        self.settings.set("muted", Value::Array(keys));
        if let Some(b) = self.bufs.borrow_mut().get_mut(&buffer) {
            if b.info.muted.is_some() {
                b.info.muted = Some(on);
            }
            if on {
                b.unread = 0;
            }
        }
        if let Some(network) = self.network_of(buffer) {
            self.backend_of(network, |b| {
                if let Backend::Lounge(a) = b {
                    a.set_muted(buffer, on);
                }
            });
        }
        if let Some(w) = self.window() {
            w.buffer_changed(buffer);
        }
    }

    fn per_buffer(&self, setting: &str, buffer: u64) -> Option<String> {
        self.settings
            .get(setting)
            .get(self.key_of(buffer))
            .and_then(Value::as_str)
            .map(String::from)
    }

    fn set_per_buffer(&self, setting: &str, buffer: u64, value: &str) {
        let mut m = self
            .settings
            .get(setting)
            .as_object()
            .cloned()
            .unwrap_or_default();
        m.insert(self.key_of(buffer), value.into());
        self.settings.set(setting, Value::Object(m));
    }

    /// "comic" or "text".
    pub fn view_of(&self, buffer: u64) -> String {
        if self.kind_of(buffer) == Some(BufferKind::Server)
            || !self.comics.borrow().contains_key(&buffer)
        {
            return "text".into();
        }
        self.per_buffer("views", buffer)
            .unwrap_or_else(|| self.settings.str("default_view"))
    }

    pub fn set_view(&self, buffer: u64, view: &str) {
        self.set_per_buffer("views", buffer, view);
    }

    pub fn background_of(&self, buffer: u64) -> String {
        let bgs = self.art.backgrounds();
        let name = self
            .per_buffer("backgrounds", buffer)
            .or_else(|| Some(self.settings.str("default_background")).filter(|s| !s.is_empty()))
            .unwrap_or_else(|| self.art.default_background());
        if bgs.contains(&name) {
            name
        } else {
            self.art.default_background()
        }
    }

    pub fn set_background(&self, buffer: u64, name: &str) {
        self.set_per_buffer("backgrounds", buffer, name);
        if let Some(w) = self.window() {
            w.restyle_buffer(buffer);
        }
    }

    pub fn set_my_character(&self, name: &str, announce: Option<bool>) -> bool {
        if !self.art.names().iter().any(|n| n == name) {
            return false;
        }
        self.cast.set_self_look(name.to_string());
        self.settings.set("my_character", name.into());
        let nicks: Vec<String> = self
            .nets
            .borrow()
            .values()
            .map(|n| n.info.nick.clone())
            .filter(|n| !n.is_empty())
            .collect();
        for nick in nicks {
            if let Some(got) = self.cast.set_look(nick.clone(), name.to_string()) {
                self.relook(&nick, &got);
            }
        }
        // Matrix keeps it in the profile
        for b in self.backends.borrow().values() {
            if let Backend::Matrix(a) = b {
                a.set_character(name.to_string());
            }
        }
        let announce = announce.unwrap_or_else(|| self.settings.bool("announce_character"));
        let w = self.window();
        if let Some(b) = w.as_ref().and_then(|w| w.current())
            && announce
            && self.kind_of(b) != Some(BufferKind::Server)
            && self
                .network_of(b)
                .is_some_and(|n| self.nets.borrow().get(&n).is_some_and(|n| n.connected))
        {
            self.say(b, &format!("# Appears as {}.", name.to_uppercase()));
        }
        if let Some(w) = w {
            w.my_look_changed();
        }
        true
    }

    /// /appear: list the characters, or become one (and say so where you are).
    fn appear(&self, buffer: u64, rest: &str) {
        let name = rest.trim().to_lowercase();
        let name = name.trim_end_matches('.');
        let list = self.art.names().join(", ");
        if name.is_empty() {
            self.session.add_line(
                buffer,
                LineKind::Info,
                trf("Characters: {list}", &[("list", &list)]),
                String::new(),
                Vec::new(),
            );
            return;
        }
        if !self.set_my_character(name, Some(false)) {
            self.session.add_line(
                buffer,
                LineKind::Error,
                trf(
                    "No character called {n}. Characters: {list}",
                    &[("n", name), ("list", &list)],
                ),
                String::new(),
                Vec::new(),
            );
            return;
        }
        if self.kind_of(buffer) != Some(BufferKind::Server) {
            self.say(buffer, &format!("# Appears as {}.", name.to_uppercase()));
        }
    }

    // ------------------------------------------------------------ doing

    /// A line the user typed in buffer: the core carries it out; what is left is the app's.
    pub fn send_input(self: &Rc<Self>, buffer: u64, text: &str) {
        let Some(network) = self.network_of(buffer) else {
            return;
        };
        if buffer >= STATUS_IDS {
            let id = self
                .nets
                .borrow()
                .get(&network)
                .map(|n| n.config_id.clone())
                .unwrap_or_default();
            self.lounge_status(&id, &tr("Not logged in to The Lounge"), true);
            return;
        }
        let r = self.backend_of(network, |b| match b {
            Backend::Irc(n) => n.input(buffer, text.to_string()),
            Backend::Lounge(a) => a.input(buffer, text.to_string()),
            Backend::Matrix(a) => a.input(buffer, text.to_string()),
        });
        let Some(r) = r else { return };
        match r {
            Input::Done => {}
            Input::Open { buffer } => self.want_open(buffer),
            Input::Close { buffer } => self.close_buffer(buffer),
            Input::Clear { buffer } => self.clear_buffer(buffer),
            Input::Appear { buffer, character } => self.appear(buffer, &character),
            Input::Bans { buffer } => {
                if let Some(w) = self.window() {
                    crate::dialogs::bans(&w, buffer);
                }
            }
            Input::Whois { nick } => {
                let key = (network, self.lower(network, &nick));
                self.whois_pending.borrow_mut().insert(key, Instant::now());
            }
            Input::Ignore { network, masks } => {
                if let Some(id) = self.config_id_of(network) {
                    self.settings.edit_network(&id, move |n| {
                        n.insert(
                            "ignore".into(),
                            Value::Array(masks.into_iter().map(Value::String).collect()),
                        );
                    });
                    self.ignoring_changed(network);
                }
            }
            Input::Nick { nick } => {
                if let Some(id) = self
                    .nets
                    .borrow()
                    .get(&network)
                    .map(|n| n.config_id.clone())
                    && self.is_irc(network)
                {
                    self.settings.edit_network(&id, |n| {
                        n.insert("nick".into(), nick.into());
                    });
                }
            }
        }
    }

    /// Say text in buffer (no /command).
    pub fn say(&self, buffer: u64, text: &str) {
        let Some(network) = self.network_of(buffer) else {
            return;
        };
        self.backend_of(network, |b| match b {
            Backend::Irc(n) => n.say(buffer, text.to_string(), false),
            Backend::Lounge(a) => a.say(buffer, text.to_string(), false),
            Backend::Matrix(a) => a.say(buffer, text.to_string(), false),
        });
    }

    /// Show a buffer, now or as soon as it is there.
    pub fn want_open(&self, buffer: u64) {
        if self.bufs.borrow().contains_key(&buffer) {
            if let Some(w) = self.window() {
                w.show_buffer(Some(buffer));
            }
        } else {
            self.pending_open.borrow_mut().push(buffer);
        }
    }

    /// A private conversation with nick.
    pub fn open_query(self: &Rc<Self>, network: u64, nick: &str) {
        if self.is_self(network, nick) {
            return;
        }
        let l = self.lower(network, nick);
        let found = self
            .bufs
            .borrow()
            .values()
            .find(|b| {
                b.info.network == network
                    && b.info.kind == BufferKind::Query
                    && self.lower(network, &b.info.name) == l
            })
            .map(|b| b.info.id);
        match found {
            Some(b) => self.want_open(b),
            None => {
                if let Some(s) = self.server_of(network) {
                    self.send_input(s, &format!("/query {nick}"));
                }
            }
        }
    }

    /// Leave and close a channel, close a query; for a network's window: remove the network.
    pub fn close_buffer(self: &Rc<Self>, buffer: u64) {
        let Some((network, kind, name)) = self
            .bufs
            .borrow()
            .get(&buffer)
            .map(|b| (b.info.network, b.info.kind, b.info.name.clone()))
        else {
            return;
        };
        if kind == BufferKind::Server {
            crate::dialogs::remove_network(self, network);
            return;
        }
        if let Some(w) = self.window()
            && w.current() == Some(buffer)
        {
            let order = self.ordered();
            let i = order.iter().position(|b| *b == buffer).unwrap_or(0);
            let next = if i > 0 {
                order.get(i - 1)
            } else {
                order.get(i + 1)
            }
            .copied();
            w.show_buffer(next);
        }
        self.backend_of(network, |b| match b {
            Backend::Irc(n) => n.close(buffer, None),
            Backend::Lounge(a) => a.close(buffer),
            Backend::Matrix(a) => {
                a.input(buffer, "/leave".into());
            }
        });
        if kind == BufferKind::Channel
            && self.is_irc(network)
            && let Some(id) = self
                .nets
                .borrow()
                .get(&network)
                .map(|n| n.config_id.clone())
        {
            let l = self.lower(network, &name);
            let me = self.clone();
            self.settings.edit_network(&id, move |n| {
                if let Some(Value::Array(aj)) = n.get_mut("autojoin") {
                    aj.retain(|c| {
                        c.as_str()
                            .and_then(|c| c.split_whitespace().next())
                            .is_none_or(|c| me.lower(network, c) != l)
                    });
                }
            });
        }
    }

    pub fn clear_buffer(&self, buffer: u64) {
        self.session.clear(buffer);
    }

    /// The user looks at buffer now.
    /// Show the thread of a message (Matrix) in a buffer of its own.
    pub fn open_thread(&self, buffer: u64, msgid: &str) {
        let Some(network) = self.network_of(buffer) else {
            return;
        };
        let opened = self
            .backend_of(network, |b| match b {
                Backend::Matrix(a) => a.open_thread(buffer, msgid.to_string()),
                _ => None,
            })
            .flatten();
        if let Some(b) = opened {
            self.want_open(b);
        }
    }

    /// The Matrix account of buffer, if it is one.
    fn matrix_of<R>(&self, buffer: u64, f: impl FnOnce(&MatrixAccount) -> R) -> Option<R> {
        let network = self.network_of(buffer)?;
        self.backend_of(network, |b| match b {
            Backend::Matrix(a) => Some(f(a)),
            _ => None,
        })
        .flatten()
    }

    /// buffer shows an invitation (Matrix): join it, or close it to decline.
    pub fn is_invite(&self, buffer: u64) -> bool {
        self.bufs
            .borrow()
            .get(&buffer)
            .is_some_and(|b| b.info.group == "invites")
    }

    /// Send a file to a Matrix room (encrypted if the room is).
    pub fn send_file(&self, buffer: u64, name: &str, mime: &str, data: Vec<u8>) {
        self.matrix_of(buffer, |a| {
            a.send_file(buffer, name.into(), mime.into(), data)
        });
    }

    pub fn accept_invite(&self, buffer: u64) {
        self.matrix_of(buffer, |a| a.accept_invite(buffer));
    }

    /// The messages of buffer can be answered, changed and reacted to (Matrix).
    pub fn acts_on_messages(&self, buffer: u64) -> bool {
        self.matrix_of(buffer, |_| ()).is_some()
    }

    /// The line of buffer with the backend's id msgid, if it is still there.
    pub fn line_of(&self, buffer: u64, msgid: &str) -> Option<Line> {
        self.lines(buffer, 5000)
            .into_iter()
            .rev()
            .find(|l| l.msgid == msgid)
    }

    pub fn reply(&self, buffer: u64, msgid: &str, text: &str) {
        self.matrix_of(buffer, |a| a.reply(buffer, msgid.into(), text.into()));
    }

    pub fn edit(&self, buffer: u64, msgid: &str, text: &str) {
        self.matrix_of(buffer, |a| a.edit(buffer, msgid.into(), text.into()));
    }

    pub fn delete(&self, buffer: u64, msgid: &str) {
        self.matrix_of(buffer, |a| a.delete(buffer, msgid.into()));
    }

    /// React with key (an emoji), or take that reaction back.
    /// Whether nick in buffer is ignored: on IRC by a mask of the network, on Matrix by the
    /// account's list (the member's user id).
    pub fn is_ignored(&self, buffer: u64, nick: &str) -> bool {
        let Some(network) = self.network_of(buffer) else {
            return false;
        };
        let Some(id) = self.config_id_of(network) else {
            return false;
        };
        let member = self
            .session
            .members(buffer)
            .into_iter()
            .find(|m| self.lower(network, &m.nick) == self.lower(network, nick));
        if self.is_irc(network) {
            let masks = self
                .settings
                .network(&id)
                .map(|n| list(n.get("ignore").unwrap_or(&Value::Null)))
                .unwrap_or_default();
            let host = member.and_then(|m| m.host).unwrap_or_else(|| "*@*".into());
            let who = format!("{nick}!{host}");
            return balloon_core::ignore::ignored(&masks, &who, |t| self.lower(network, t));
        }
        let user = member
            .and_then(|m| m.account)
            .unwrap_or_else(|| nick.to_string());
        self.matrix_ignored
            .borrow()
            .get(&id)
            .is_some_and(|l| l.contains(&user))
    }

    /// Who network ignores: IRC masks, or Matrix user ids.
    pub fn ignored_list(&self, network: u64) -> Vec<String> {
        let Some(id) = self.config_id_of(network) else {
            return vec![];
        };
        if self.is_matrix(network) {
            return self
                .matrix_ignored
                .borrow()
                .get(&id)
                .cloned()
                .unwrap_or_default();
        }
        self.settings
            .network(&id)
            .map(|n| list(n.get("ignore").unwrap_or(&Value::Null)))
            .unwrap_or_default()
    }

    /// Ignore nick in buffer (on), or stop. IRC and The Lounge: their /ignore; Matrix: the
    /// account's ignore list, so the server sends nothing more of theirs.
    pub fn ignore(self: &Rc<Self>, buffer: u64, nick: &str, on: bool) {
        let Some(network) = self.network_of(buffer) else {
            return;
        };
        if self.is_matrix(network) {
            let user = self
                .session
                .members(buffer)
                .into_iter()
                .find(|m| m.nick == nick)
                .and_then(|m| m.account)
                .unwrap_or_else(|| nick.to_string());
            self.matrix_of(buffer, |a| a.ignore_user(buffer, user, on));
        } else {
            self.send_input(
                buffer,
                &format!("/{}ignore {nick}", if on { "" } else { "un" }),
            );
        }
    }

    /// Older messages in buffer, where the protocol has them (Matrix, The Lounge); asked when
    /// the user scrolls to the top, so the core asks the server at most once at a time.
    pub fn more(&self, buffer: u64) {
        let Some(network) = self.network_of(buffer) else {
            return;
        };
        self.backend_of(network, |b| match b {
            Backend::Matrix(a) => a.more(buffer),
            Backend::Lounge(a) => a.more(buffer),
            Backend::Irc(_) => {}
        });
    }

    /// The file of a Matrix message (preview: a small picture of it); a Media event.
    pub fn fetch_media(&self, buffer: u64, msgid: &str, preview: bool) {
        let got = self.matrix_of(buffer, |a| a.fetch_media(buffer, msgid.into(), preview));
        if got.is_none() && preview {
            self.previews
                .got_media(&crate::preview::media_url(buffer, msgid), None);
        }
    }

    /// Report the message msgid (Matrix) to the administrators of the user's server.
    pub fn report(&self, buffer: u64, msgid: &str, reason: &str) {
        self.matrix_of(buffer, |a| a.report(buffer, msgid.into(), reason.into()));
    }

    pub fn react(&self, buffer: u64, msgid: &str, key: &str) {
        self.matrix_of(buffer, |a| a.react(buffer, msgid.into(), key.into()));
    }

    /// We type in buffer, or stopped (Matrix tells the others).
    pub fn typing(&self, buffer: u64, typing: bool) {
        let Some(network) = self.network_of(buffer) else {
            return;
        };
        self.backend_of(network, |b| {
            if let Backend::Matrix(a) = b {
                a.typing(buffer, typing);
            }
        });
    }

    pub fn opened(&self, buffer: u64) {
        let Some(network) = self.network_of(buffer) else {
            return;
        };
        if let Some(b) = self.bufs.borrow_mut().get_mut(&buffer) {
            b.unread = 0;
            b.highlights = 0;
        }
        self.backend_of(network, |b| match b {
            Backend::Irc(n) => n.set_active(Some(buffer)),
            Backend::Lounge(a) => a.open(buffer),
            Backend::Matrix(a) => a.seen(buffer),
        });
        self.settings.set(
            "last_buffer",
            serde_json::json!([self.net_name(network), self.name_of(buffer)]),
        );
        // a channel you are in is joined again next time
        let joined = self
            .bufs
            .borrow()
            .get(&buffer)
            .is_some_and(|b| b.info.kind == BufferKind::Channel && b.info.joined);
        if joined
            && self.is_irc(network)
            && let Some(id) = self
                .nets
                .borrow()
                .get(&network)
                .map(|n| n.config_id.clone())
        {
            let name = self.name_of(buffer);
            let l = self.lower(network, &name);
            let has = self.settings.network(&id).is_some_and(|c| {
                c.get("autojoin")
                    .and_then(Value::as_array)
                    .is_some_and(|aj| {
                        aj.iter()
                            .filter_map(Value::as_str)
                            .filter_map(|c| c.split_whitespace().next())
                            .any(|c| self.lower(network, c) == l)
                    })
            });
            if !has {
                self.settings.edit_network(&id, |n| {
                    let aj = n
                        .entry("autojoin")
                        .or_insert_with(|| Value::Array(Vec::new()));
                    if let Value::Array(a) = aj {
                        a.push(name.into());
                    }
                });
            }
        }
    }

    pub fn is_connected(&self, network: u64) -> bool {
        self.nets
            .borrow()
            .get(&network)
            .is_some_and(|n| n.connected)
    }

    pub fn connect_network(self: &Rc<Self>, network: u64) {
        let lounge = self.backend_of(network, |b| match b {
            Backend::Irc(n) => {
                n.connect();
                None
            }
            Backend::Lounge(a) => Some(a.clone()),
            Backend::Matrix(a) => {
                a.connect();
                None
            }
        });
        if let Some(Some(a)) = lounge {
            if !a.is_logged_in() {
                a.connect();
            } else if let Some(s) = self.server_of(network) {
                self.send_input(s, "/connect");
            }
        }
    }

    pub fn disconnect_network(self: &Rc<Self>, network: u64) {
        let lounge = self.backend_of(network, |b| match b {
            Backend::Irc(n) => {
                n.disconnect(Some("Sloppy Balloon".into()), false);
                false
            }
            Backend::Lounge(_) => true,
            Backend::Matrix(a) => {
                a.disconnect();
                false
            }
        });
        if lounge == Some(true)
            && let Some(s) = self.server_of(network)
        {
            self.send_input(s, "/disconnect");
        }
    }

    pub fn request_bans(&self, buffer: u64) {
        let Some(network) = self.network_of(buffer) else {
            return;
        };
        self.backend_of(network, |b| match b {
            Backend::Irc(n) => n.request_bans(buffer),
            Backend::Lounge(a) => a.request_bans(buffer),
            Backend::Matrix(_) => {}
        });
    }

    /// Find out nick's user@host quietly (for a ban mask).
    pub fn lookup_host(&self, network: u64, nick: &str) {
        self.backend_of(network, |b| match b {
            Backend::Irc(n) => n.lookup_host(nick.to_string()),
            Backend::Lounge(a) => a.lookup_host(network, nick.to_string()),
            Backend::Matrix(_) => {}
        });
    }

    pub fn set_topic(self: &Rc<Self>, buffer: u64, text: &str) {
        let Some(network) = self.network_of(buffer) else {
            return;
        };
        if self.is_lounge(network) || self.is_matrix(network) {
            if !text.is_empty() || self.is_matrix(network) {
                self.send_input(buffer, &format!("/topic {text}"));
            }
        } else {
            let name = self.name_of(buffer);
            self.backend_of(network, |b| {
                if let Backend::Irc(n) = b {
                    n.send(format!("TOPIC {name} :{text}"));
                }
            });
        }
    }

    /// Where a file for buffer goes: The Lounge's own uploader, or the chosen file host.
    pub fn lounge_uploads(&self, buffer: u64) -> Option<Arc<LoungeAccount>> {
        let network = self.network_of(buffer)?;
        self.backend_of(network, |b| match b {
            Backend::Lounge(a) if a.takes_uploads() => Some(a.clone()),
            _ => None,
        })
        .flatten()
    }

    // ------------------------------------------------------------ networks (settings)

    /// A network added or changed in the network dialog: (re)connected.
    pub fn save_network(self: &Rc<Self>, cfg: Map<String, Value>, new: bool) {
        let cfg = if new {
            self.settings.add_network(cfg)
        } else {
            self.settings.replace_network(cfg.clone());
            let id = cfg
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            self.stop_backend(&id);
            cfg
        };
        let id = cfg
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let mut start = cfg.clone();
        if new {
            start.insert("autoconnect".into(), true.into());
        }
        self.start_backend(&start);
        let me = self.clone();
        glib::idle_add_local_once(move || {
            let Some(w) = me.window() else { return };
            if w.current().is_none() {
                let first = me
                    .nets
                    .borrow()
                    .values()
                    .filter(|n| n.config_id == id)
                    .map(|n| n.info.server)
                    .min();
                w.show_buffer(first);
            }
        });
    }

    pub fn remove_network_now(&self, config_id: &str) {
        self.stop_backend(config_id);
        self.settings.remove_network(config_id);
        // a Matrix account's keys and cache go with it
        let _ = std::fs::remove_dir_all(Self::matrix_store(config_id));
    }

    pub fn config_id_of(&self, network: u64) -> Option<String> {
        self.nets
            .borrow()
            .get(&network)
            .map(|n| n.config_id.clone())
    }

    // ------------------------------------------------------------ style

    pub fn apply_color_scheme(&self) {
        let cs = match self.settings.str("color_scheme").as_str() {
            "light" => adw::ColorScheme::ForceLight,
            "dark" => adw::ColorScheme::ForceDark,
            _ => adw::ColorScheme::Default,
        };
        adw::StyleManager::default().set_color_scheme(cs);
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
            css.push_str(&format!(
                ".balloon-chat, .balloon-chat text {{ background-color: {bg}; color: {fg}; }}\n"
            ));
        }
        css += CSS;
        self.css.load_from_string(&css);
    }

    /// The look changed (theme, fonts, dark style): everything drawn again.
    pub fn restyle(&self) {
        self.renderers.clear();
        self.update_css();
        if let Some(w) = self.window() {
            w.restyle();
        }
    }

    /// Picture or link previews turned on or off: comics and text views again.
    pub fn previews_changed(&self) {
        self.rebuild_comics();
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
            // Matrix: by group (spaces, then loose rooms, then private conversations)
            rest.sort_by_key(|b| {
                let group = match b.info.group.as_str() {
                    "" => (0, String::new()),
                    "invites" => (0, String::new()),
                    "rooms" => (2, String::new()),
                    "people" => (3, String::new()),
                    space => (1, space.to_lowercase()),
                };
                let title = if b.info.title.is_empty() {
                    &b.info.name
                } else {
                    &b.info.title
                };
                (
                    group,
                    b.info.kind != BufferKind::Channel,
                    title.to_lowercase(),
                )
            });
            out.extend(rest.iter().map(|b| b.info.id));
        }
        out
    }

    pub fn quit(&self) {
        for b in self.backends.borrow().values() {
            match b {
                Backend::Irc(n) => n.disconnect(Some("Sloppy Balloon".into()), false),
                Backend::Lounge(a) => a.disconnect(false),
                Backend::Matrix(a) => a.disconnect(),
            }
        }
        self.settings.save();
    }

    /// Logged in to an IRC network: the user's own commands ("perform").
    fn on_welcome(self: &Rc<Self>, network: u64) {
        let Some(id) = self.config_id_of(network) else {
            return;
        };
        let Some(cfg) = self.settings.network(&id) else {
            return;
        };
        let Some(server) = self.server_of(network) else {
            return;
        };
        for cmd in cfg
            .get("perform")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if !cmd.trim().is_empty() {
                self.send_input(server, cmd.trim());
            }
        }
    }
}

/// A Matrix message with a picture to show: an image, or a video with a small picture.
pub fn shows_picture(line: &Line) -> bool {
    line.code == "media"
        && !line.msgid.is_empty()
        && matches!(
            line.tags.get("media").map(String::as_str),
            Some("image" | "video")
        )
}

fn list(v: &Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|w| !w.is_empty())
        .map(String::from)
        .collect()
}

/// A message's reactions as the comic's stickers: "🎈 2", or "👍" for one.
fn stickers(line: &Line) -> Vec<String> {
    line.reactions
        .iter()
        .map(|r| {
            if r.count > 1 {
                format!("{} {}", r.key, r.count)
            } else {
                r.key.clone()
            }
        })
        .collect()
}

/// The sticker of a message's thread, which opens it.
fn thread_sticker(line: &Line) -> Option<balloon_core::comic::engine::Link> {
    (line.thread_replies > 0 && !line.msgid.is_empty()).then(|| balloon_core::comic::engine::Link {
        label: format!("💬 {}", line.thread_replies),
        url: format!("{}{}", crate::textview::THREAD_LINK, line.msgid),
    })
}

/// What an answer quotes, in short: "alice: who left the…".
fn quote_of(q: &balloon_core::model::Quote) -> String {
    let t = strip(q.text.clone())
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if q.nick.is_empty() {
        t
    } else {
        format!("{}: {t}", q.nick)
    }
}
