//! The window: networks and channels on the left, the buffer (comic or text) in the middle,
//! the people in it on the right, and the line to type in at the bottom.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use adw::prelude::*;
use balloon_core::format::strip;
use balloon_core::model::{BufferKind, Line};
use gtk::{gdk, gio, glib, graphene, pango};
use serde_json::Value;

use crate::app::App;
use crate::comic::{ComicView, Portrait, capitalize, character_picker};
use crate::dialogs;
use crate::i18n::{tr, trf};
use crate::textview::TextPage;
use crate::theme::text_theme;

/// pt: 100% in the zoom of the text view
const TEXT_SIZE: f64 = 11.0;

const COMMANDS: &[&str] = &[
    "/join", "/part", "/msg", "/query", "/me", "/nick", "/topic", "/whois", "/mode", "/op",
    "/deop", "/voice", "/devoice", "/kick", "/ban", "/invite", "/away", "/back", "/notice",
    "/ctcp", "/ping", "/names", "/list", "/quote", "/close", "/clear", "/appear", "/connect",
    "/quit", "/help", "/cycle", "/banlist",
];
/// what Tab fills in right after a command: channels, or nicks (MANY_NICKS: also after other nicks)
const CHANNEL_ARGS: &[&str] = &["/join", "/part", "/cycle", "/names"];
const NICK_ARGS: &[&str] = &[
    "/msg", "/query", "/whois", "/kick", "/ban", "/invite", "/notice", "/ctcp", "/ping",
];
const MANY_NICKS: &[&str] = &["/op", "/deop", "/voice", "/devoice"];

/// A buffer's two views, comic and text.
struct Page {
    stack: gtk::Stack,
    text: Rc<TextPage>,
    comic: Option<Rc<ComicView>>,
}

impl Page {
    fn show(&self, view: &str) {
        self.stack
            .set_visible_child_name(if view == "comic" && self.comic.is_some() {
                "comic"
            } else {
                "text"
            });
    }

    fn comic_shown(&self) -> Option<&Rc<ComicView>> {
        self.comic
            .as_ref()
            .filter(|_| self.stack.visible_child_name().as_deref() == Some("comic"))
    }
}

/// Tab completion going on: (start, before, after, candidates, which one now).
struct Completing {
    start: usize,
    before: String,
    after: String,
    cands: Vec<String>,
    i: usize,
}

/// What Enter does with the message line, besides sending it.
enum Compose {
    Reply { buffer: u64, msgid: String },
    Edit { buffer: u64, msgid: String },
}

pub struct Window {
    app: Weak<App>,
    search_bar: gtk::SearchBar,
    search: gtk::SearchEntry,
    search_count: gtk::Label,
    pub win: adw::ApplicationWindow,
    sidebar: Sidebar,
    title: adw::WindowTitle,
    banner: adw::Banner,
    view_comic: gtk::ToggleButton,
    view_text: gtk::ToggleButton,
    view_box: gtk::Box,
    channels_btn: gtk::ToggleButton,
    members_btn: gtk::ToggleButton,
    buf_menu: gtk::MenuButton,
    mentions_btn: gtk::MenuButton,
    mentions_badge: gtk::Label,
    mentions_list: gtk::ListBox,
    mentions_clear: gtk::Button,
    topic_bar: gtk::Label,
    topic_text: gtk::TextView,
    topic_stack: gtk::Stack,
    topic_rev: gtk::Revealer,
    topic_buffer: Cell<Option<u64>>,
    stack: gtk::Stack,
    input_box: gtk::Box,
    entry: gtk::Entry,
    typing: gtk::Box,
    typing_rev: gtk::Revealer,
    /// we told the current buffer that we type
    typing_sent: Cell<bool>,
    /// what the message line does now: answer or change a message
    compose: RefCell<Option<Compose>>,
    compose_rev: gtk::Revealer,
    compose_label: gtk::Label,
    nick_btn: gtk::Button,
    me_portrait: Portrait,
    members: Members,
    nav: adw::OverlaySplitView,
    split: adw::OverlaySplitView,
    pub toasts: adw::ToastOverlay,
    bg_action: gio::SimpleAction,
    zoom_label: RefCell<Option<gtk::Button>>,
    pages: RefCell<HashMap<u64, Page>>,
    buffer: Cell<Option<u64>>,
    /// the right-clicked buffer, for its menu's actions
    menu_buffer: Cell<Option<u64>>,
    syncing: Cell<bool>,
    history: RefCell<HashMap<u64, Vec<String>>>,
    hpos: RefCell<HashMap<u64, usize>>,
    drafts: RefCell<HashMap<u64, String>>,
    completing: RefCell<Option<Completing>>,
    completing_now: Cell<bool>,
}

fn esc(s: &str) -> String {
    glib::markup_escape_text(s).to_string()
}

impl Window {
    pub fn new(app: &Rc<App>) -> Rc<Window> {
        let s = &app.settings;
        let geo = s.get("window");
        let num = |k: &str, d: i64| geo.get(k).and_then(Value::as_i64).unwrap_or(d) as i32;
        let win = adw::ApplicationWindow::builder()
            .application(&app.gtk)
            .title(crate::NAME)
            .default_width(num("width", 1200))
            .default_height(num("height", 800))
            .width_request(360)
            .height_request(360)
            .build();
        if geo
            .get("maximized")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            win.maximize();
        }

        // ---- sidebar
        let sidebar = Sidebar::new();
        let side_tv = adw::ToolbarView::new();
        let side_hb = adw::HeaderBar::new();
        side_hb.pack_start(
            &gtk::Button::builder()
                .icon_name("list-add-symbolic")
                .tooltip_text(tr("Add a network"))
                .action_name("app.add-network")
                .build(),
        );
        let menu = gio::Menu::new();
        let sec = gio::Menu::new();
        sec.append(Some(&tr("Add network…")), Some("app.add-network"));
        sec.append(Some(&tr("Preferences")), Some("app.preferences"));
        sec.append(
            Some(&tr("Keyboard shortcuts")),
            Some("win.show-help-overlay"),
        );
        sec.append(Some(&tr("About Sloppy Balloon")), Some("app.about"));
        menu.append_section(None, &sec);
        side_hb.pack_end(
            &gtk::MenuButton::builder()
                .icon_name("open-menu-symbolic")
                .menu_model(&menu)
                .primary(true)
                .tooltip_text(tr("Main menu"))
                .build(),
        );
        side_tv.add_top_bar(&side_hb);
        side_tv.set_content(Some(&sidebar.widget));

        // ---- header
        let title = adw::WindowTitle::new(crate::NAME, "");
        let hb = adw::HeaderBar::builder().title_widget(&title).build();
        let view_comic = gtk::ToggleButton::builder()
            .icon_name("balloon-symbolic")
            .tooltip_text(tr("Comic view (Ctrl+E)"))
            .build();
        let view_text = gtk::ToggleButton::builder()
            .icon_name("balloon-text-symbolic")
            .tooltip_text(tr("Text view (Ctrl+E)"))
            .group(&view_comic)
            .build();
        let view_box = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        view_box.add_css_class("linked");
        view_box.append(&view_comic);
        view_box.append(&view_text);
        let channels_btn = gtk::ToggleButton::builder()
            .icon_name("sidebar-show-symbolic")
            .active(s.get("show_channels").as_bool().unwrap_or(true))
            .tooltip_text(tr("Networks and channels (F9)"))
            .build();
        hb.pack_start(&channels_btn);
        hb.pack_start(&view_box);
        let members_btn = gtk::ToggleButton::builder()
            .icon_name("system-users-symbolic")
            .active(s.get("show_members").as_bool().unwrap_or(true))
            .tooltip_text(tr("People (Ctrl+P)"))
            .build();
        let buf_menu = gtk::MenuButton::builder()
            .icon_name("view-more-symbolic")
            .tooltip_text(tr("Channel menu"))
            .menu_model(&gio::Menu::new())
            .build();
        hb.pack_end(&buf_menu);
        hb.pack_end(&members_btn);

        // mentions
        let mentions_badge = gtk::Label::builder()
            .halign(gtk::Align::End)
            .valign(gtk::Align::Start)
            .visible(false)
            .can_target(false)
            .build();
        for c in ["balloon-badge", "highlight", "balloon-corner"] {
            mentions_badge.add_css_class(c);
        }
        let ov = gtk::Overlay::new();
        ov.set_child(Some(&gtk::Image::from_icon_name(
            "balloon-mention-symbolic",
        )));
        ov.add_overlay(&mentions_badge);
        let mentions_list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .build();
        mentions_list.add_css_class("navigation-sidebar");
        let ph = gtk::Label::builder()
            .label(tr("Nobody has mentioned you yet"))
            .margin_top(24)
            .margin_bottom(24)
            .margin_start(12)
            .margin_end(12)
            .build();
        ph.add_css_class("dim-label");
        mentions_list.set_placeholder(Some(&ph));
        let sc = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(460)
            .min_content_width(360)
            .child(&mentions_list)
            .build();
        let head = gtk::Box::builder()
            .spacing(6)
            .margin_start(8)
            .margin_end(4)
            .margin_bottom(4)
            .build();
        let mt = gtk::Label::builder()
            .label(tr("Mentions"))
            .xalign(0.0)
            .hexpand(true)
            .build();
        mt.add_css_class("heading");
        let mentions_clear = gtk::Button::builder()
            .label(tr("Clear"))
            .tooltip_text(tr("Empty this list"))
            .build();
        mentions_clear.add_css_class("flat");
        head.append(&mt);
        head.append(&mentions_clear);
        let mbox = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .margin_top(4)
            .width_request(380)
            .build();
        mbox.append(&head);
        mbox.append(&sc);
        let pop = gtk::Popover::builder().child(&mbox).build();
        let mentions_btn = gtk::MenuButton::builder()
            .child(&ov)
            .popover(&pop)
            .tooltip_text(tr("Mentions (Ctrl+Shift+M)"))
            .build();
        hb.pack_end(&mentions_btn);

        // ---- banner, topic, pages
        let banner = adw::Banner::builder().button_label(tr("Connect")).build();
        let topic_bar = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(pango::WrapMode::WordChar)
            .margin_start(12)
            .margin_end(12)
            .margin_top(4)
            .margin_bottom(4)
            .tooltip_text(tr("Double-click to change the topic"))
            .build();
        topic_bar.add_css_class("balloon-topic");
        let topic_text = gtk::TextView::builder()
            .wrap_mode(gtk::WrapMode::WordChar)
            .hexpand(true)
            .accepts_tab(false)
            .top_margin(4)
            .bottom_margin(4)
            .left_margin(6)
            .right_margin(6)
            .build();
        topic_text.add_css_class("balloon-topic-edit");
        let save = gtk::Button::builder()
            .label(tr("Save"))
            .valign(gtk::Align::Start)
            .build();
        save.add_css_class("suggested-action");
        let cancel = gtk::Button::builder()
            .icon_name("window-close-symbolic")
            .tooltip_text(tr("Cancel (Escape)"))
            .valign(gtk::Align::Start)
            .build();
        cancel.add_css_class("flat");
        let edit = gtk::Box::builder()
            .spacing(6)
            .margin_start(8)
            .margin_end(8)
            .margin_top(4)
            .margin_bottom(4)
            .build();
        edit.append(&topic_text);
        edit.append(&save);
        edit.append(&cancel);
        let topic_stack = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .vhomogeneous(false)
            .interpolate_size(true)
            .build();
        topic_stack.add_named(&topic_bar, Some("show"));
        topic_stack.add_named(&edit, Some("edit"));
        let topic_rev = gtk::Revealer::builder()
            .child(&topic_stack)
            .transition_type(gtk::RevealerTransitionType::SlideDown)
            .build();
        let stack = gtk::Stack::builder().vexpand(true).hexpand(true).build();
        let placeholder = adw::StatusPage::builder()
            .icon_name("balloon-symbolic")
            .title(tr("Welcome to Sloppy Balloon"))
            .description(tr(
                "IRC as a comic strip — or as plain text, whichever you like. Add an IRC network or your The Lounge account to start.",
            ))
            .build();
        let start = gtk::Button::builder()
            .label(tr("Add network…"))
            .action_name("app.add-network")
            .halign(gtk::Align::Center)
            .build();
        start.add_css_class("pill");
        start.add_css_class("suggested-action");
        placeholder.set_child(Some(&start));
        stack.add_named(&placeholder, Some("empty"));

        // ---- input
        let me_btn = gtk::MenuButton::builder()
            .tooltip_text(tr("Your character"))
            .valign(gtk::Align::Center)
            .build();
        me_btn.add_css_class("flat");
        let me_portrait = Portrait::new(app, &app.cast.self_look(), 28);
        me_btn.set_child(Some(&me_portrait.widget));
        let a = Rc::downgrade(app);
        me_btn.set_popover(Some(&character_picker(app, move |name| {
            if let Some(app) = a.upgrade() {
                app.set_my_character(&name, None);
            }
        })));
        let nick_btn = gtk::Button::builder()
            .valign(gtk::Align::Center)
            .tooltip_text(tr("Change nickname"))
            .build();
        nick_btn.add_css_class("flat");
        let entry = gtk::Entry::builder()
            .hexpand(true)
            .placeholder_text(tr("Message"))
            .build();
        let send = gtk::Button::builder()
            .icon_name("mail-send-symbolic")
            .tooltip_text(tr("Send"))
            .valign(gtk::Align::Center)
            .build();
        send.add_css_class("circular");
        let attach = gtk::Button::builder()
            .icon_name("mail-attachment-symbolic")
            .tooltip_text(tr("Send a file"))
            .valign(gtk::Align::Center)
            .build();
        attach.add_css_class("flat");
        let input_box = gtk::Box::builder()
            .spacing(6)
            .margin_start(8)
            .margin_end(8)
            .margin_top(6)
            .margin_bottom(6)
            .build();
        input_box.append(&me_btn);
        input_box.append(&nick_btn);
        input_box.append(&attach);
        input_box.append(&entry);
        input_box.append(&send);

        // searching the text of the window shown
        let search = gtk::SearchEntry::builder()
            .placeholder_text(tr("Search in this window"))
            .width_chars(30)
            .build();
        let search_count = gtk::Label::builder()
            .css_classes(["dim-label", "numeric"])
            .build();
        let search_up = gtk::Button::builder()
            .icon_name("go-up-symbolic")
            .tooltip_text(tr("Older"))
            .css_classes(["flat"])
            .build();
        let search_down = gtk::Button::builder()
            .icon_name("go-down-symbolic")
            .tooltip_text(tr("Newer"))
            .css_classes(["flat"])
            .build();
        let search_row = gtk::Box::builder().spacing(6).build();
        search_row.append(&search);
        search_row.append(&search_count);
        search_row.append(&search_up);
        search_row.append(&search_down);
        let search_bar = gtk::SearchBar::builder()
            .child(&search_row)
            .show_close_button(true)
            .build();
        search_bar.connect_entry(&search);
        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        content.append(&search_bar);
        content.append(&stack);

        let members = Members::new();
        let split = adw::OverlaySplitView::builder()
            .sidebar_position(gtk::PackType::End)
            .content(&content)
            .min_sidebar_width(180.0)
            .max_sidebar_width(260.0)
            .show_sidebar(members_btn.is_active())
            .build();
        members_btn
            .bind_property("active", &split, "show-sidebar")
            .bidirectional()
            .sync_create()
            .build();

        // who is typing: their little portraits, each thinking "…"
        let typing = gtk::Box::builder()
            .spacing(4)
            .margin_start(12)
            .margin_end(12)
            .margin_top(3)
            .margin_bottom(3)
            .build();
        let typing_rev = gtk::Revealer::builder()
            .transition_type(gtk::RevealerTransitionType::SlideUp)
            .child(&typing)
            .build();
        // answering or changing a message: which, above the message line
        let compose_label = gtk::Label::builder()
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(pango::EllipsizeMode::End)
            .build();
        let compose_close = gtk::Button::builder()
            .icon_name("window-close-symbolic")
            .css_classes(["flat", "circular"])
            .tooltip_text(tr("Cancel"))
            .build();
        let compose_box = gtk::Box::builder()
            .spacing(8)
            .margin_start(12)
            .margin_end(8)
            .margin_top(2)
            .margin_bottom(2)
            .build();
        compose_box.append(&gtk::Image::from_icon_name("mail-reply-sender-symbolic"));
        compose_box.append(&compose_label);
        compose_box.append(&compose_close);
        let compose_rev = gtk::Revealer::builder()
            .transition_type(gtk::RevealerTransitionType::SlideUp)
            .child(&compose_box)
            .build();
        let main = gtk::Box::new(gtk::Orientation::Vertical, 0);
        main.append(&banner);
        main.append(&topic_rev);
        main.append(&split);
        main.append(&typing_rev);
        main.append(&compose_rev);
        let tv = adw::ToolbarView::new();
        tv.add_top_bar(&hb);
        tv.set_content(Some(&main));
        tv.add_bottom_bar(&input_box);
        tv.set_bottom_bar_style(adw::ToolbarStyle::Raised);
        let nav = adw::OverlaySplitView::builder()
            .content(&tv)
            .min_sidebar_width(200.0)
            .max_sidebar_width(280.0)
            .show_sidebar(channels_btn.is_active())
            .build();
        channels_btn
            .bind_property("active", &nav, "show-sidebar")
            .bidirectional()
            .sync_create()
            .build();
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&nav));
        win.set_content(Some(&toasts));
        let bp = adw::Breakpoint::new(
            adw::BreakpointCondition::parse("max-width: 640sp").expect("a condition"),
        );
        bp.add_setter(&nav, "collapsed", Some(&true.to_value()));
        bp.add_setter(&split, "collapsed", Some(&true.to_value()));
        win.add_breakpoint(bp);

        let bg_action = gio::SimpleAction::new_stateful(
            "background",
            Some(glib::VariantTy::STRING),
            &"".to_variant(),
        );

        let w = Rc::new(Window {
            app: Rc::downgrade(app),
            search_bar: search_bar.clone(),
            search: search.clone(),
            search_count: search_count.clone(),
            win,
            sidebar,
            title,
            banner,
            view_comic,
            view_text,
            view_box,
            channels_btn,
            members_btn,
            buf_menu,
            mentions_btn,
            mentions_badge,
            mentions_list,
            mentions_clear,
            topic_bar,
            topic_text,
            topic_stack,
            topic_rev,
            topic_buffer: Cell::new(None),
            stack,
            input_box,
            entry,
            typing,
            typing_rev,
            typing_sent: Cell::new(false),
            compose: RefCell::new(None),
            compose_rev,
            compose_label,
            nick_btn,
            me_portrait,
            members,
            nav,
            split,
            toasts,
            bg_action,
            zoom_label: RefCell::new(None),
            pages: RefCell::new(HashMap::new()),
            buffer: Cell::new(None),
            menu_buffer: Cell::new(None),
            syncing: Cell::new(false),
            history: RefCell::new(HashMap::new()),
            hpos: RefCell::new(HashMap::new()),
            drafts: RefCell::new(HashMap::new()),
            completing: RefCell::new(None),
            completing_now: Cell::new(false),
        });
        w.wire(app, &side_tv, &send, &attach, &save, &cancel, &tv);
        w.actions(app);
        w.mentions_changed();
        w.show_buffer(None);
        w
    }

    pub fn app(&self) -> Option<Rc<App>> {
        self.app.upgrade()
    }

    #[allow(clippy::too_many_arguments)]
    fn wire(
        self: &Rc<Self>,
        app: &Rc<App>,
        side_tv: &adw::ToolbarView,
        send: &gtk::Button,
        attach: &gtk::Button,
        save: &gtk::Button,
        cancel: &gtk::Button,
        tv: &adw::ToolbarView,
    ) {
        let me = Rc::downgrade(self);
        let on = move |f: fn(&Rc<Window>)| {
            let me = me.clone();
            move || {
                if let Some(me) = me.upgrade() {
                    f(&me);
                }
            }
        };
        // the sidebars can be dragged wider
        self.nav.set_sidebar(Some(&self.resizable(
            app,
            &self.nav,
            side_tv.upcast_ref(),
            "channels_width",
            1.0,
            160,
            480,
        )));
        self.split.set_sidebar(Some(&self.resizable(
            app,
            &self.split,
            self.members.widget.upcast_ref(),
            "members_width",
            -1.0,
            140,
            420,
        )));
        let me = Rc::downgrade(self);
        self.sidebar.list.connect_row_selected(move |_, row| {
            let (Some(me), Some(row)) = (me.upgrade(), row) else {
                return;
            };
            if me.sidebar.selecting.get() {
                return;
            }
            if let Some(b) = Sidebar::buffer_of(row) {
                me.show_buffer(Some(b));
            }
        });
        let click = gtk::GestureClick::builder().button(3).build();
        let me = Rc::downgrade(self);
        click.connect_pressed(move |_, _n, x, y| {
            if let Some(me) = me.upgrade() {
                me.sidebar_menu(x, y);
            }
        });
        self.sidebar.list.add_controller(click);
        let me = Rc::downgrade(self);
        self.entry.connect_activate(move |_| {
            if let Some(me) = me.upgrade() {
                me.on_enter();
            }
        });
        let me = Rc::downgrade(self);
        self.entry.connect_changed(move |_| {
            if let Some(me) = me.upgrade() {
                if !me.completing_now.get() {
                    me.completing.borrow_mut().take();
                }
                me.tell_typing();
            }
        });
        let e = self.entry.clone();
        send.connect_clicked(move |_| e.emit_activate());
        if let Some(close) = self
            .compose_rev
            .child()
            .and_then(|b| b.last_child())
            .and_downcast::<gtk::Button>()
        {
            let me = Rc::downgrade(self);
            close.connect_clicked(move |_| {
                if let Some(me) = me.upgrade() {
                    me.end_compose(true);
                }
            });
        }
        let f = on(|w| w.choose_files());
        attach.connect_clicked(move |_| f());
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let me = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _code, state| {
            let Some(me) = me.upgrade() else {
                return glib::Propagation::Proceed;
            };
            if me.on_key(key, state) {
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        self.entry.add_controller(keys);
        let f = on(|w| {
            if let (Some(app), Some(b)) = (w.app(), w.buffer.get())
                && let Some(n) = app.network_of(b)
            {
                // connected: the banner is an invitation's, to join
                if app.is_invite(b) && app.is_connected(n) {
                    app.accept_invite(b);
                    w.banner.set_revealed(false);
                } else {
                    app.connect_network(n);
                }
            }
        });
        self.banner.connect_button_clicked(move |_| f());
        let f = on(|w| w.ask_nick());
        self.nick_btn.connect_clicked(move |_| f());
        let me = Rc::downgrade(self);
        self.view_comic.connect_toggled(move |_| {
            if let Some(me) = me.upgrade() {
                me.on_view_toggled();
            }
        });
        // the topic: double-click to change it in place (Enter saves, Escape cancels)
        let dbl = gtk::GestureClick::new();
        let me = Rc::downgrade(self);
        dbl.connect_pressed(move |_, n, _, _| {
            if let Some(me) = me.upgrade()
                && n == 2
                && let Some(b) = me.buffer.get()
            {
                me.edit_topic(b);
            }
        });
        self.topic_bar.add_controller(dbl);
        let f = on(|w| w.save_topic());
        save.connect_clicked(move |_| f());
        let f = on(|w| w.end_topic());
        cancel.connect_clicked(move |_| f());
        let tk = gtk::EventControllerKey::new();
        let me = Rc::downgrade(self);
        tk.connect_key_pressed(move |_, key, _, _| {
            let Some(me) = me.upgrade() else {
                return glib::Propagation::Proceed;
            };
            match key {
                gdk::Key::Return | gdk::Key::KP_Enter => me.save_topic(),
                gdk::Key::Escape => me.end_topic(),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        self.topic_text.add_controller(tk);
        // mentions
        let f = on(|w| w.fill_mentions());
        if let Some(p) = self.mentions_btn.popover() {
            p.connect_show(move |_| f());
        }
        let a = Rc::downgrade(app);
        self.mentions_clear.connect_clicked(move |_| {
            if let Some(a) = a.upgrade() {
                a.clear_mentions();
            }
        });
        let me = Rc::downgrade(self);
        self.mentions_list.connect_row_activated(move |_, row| {
            if let Some(me) = me.upgrade() {
                me.on_mention(row);
            }
        });
        // the channel menu, made when it opens
        let me = Rc::downgrade(self);
        self.buf_menu.connect_active_notify(move |btn| {
            if let Some(me) = me.upgrade()
                && btn.is_active()
            {
                me.open_buf_menu();
            }
        });
        // people
        let me = Rc::downgrade(self);
        self.members.list.connect_row_activated(move |_, row| {
            if let Some(me) = me.upgrade()
                && let (Some(app), Some(b)) = (me.app(), me.buffer.get())
                && let Some(n) = app.network_of(b)
            {
                app.open_query(n, &Members::nick_of(row));
            }
        });
        let click = gtk::GestureClick::builder().button(3).build();
        let me = Rc::downgrade(self);
        click.connect_pressed(move |_, _n, x, y| {
            if let Some(me) = me.upgrade() {
                me.member_menu(x, y);
            }
        });
        self.members.list.add_controller(click);
        let me = Rc::downgrade(self);
        self.split.connect_show_sidebar_notify(move |s| {
            if let Some(me) = me.upgrade()
                && let (Some(app), Some(b)) = (me.app(), me.buffer.get())
                && app.kind_of(b) == Some(BufferKind::Channel)
                && !s.is_collapsed()
            {
                app.settings.set("show_members", s.shows_sidebar().into());
            }
        });
        let a = Rc::downgrade(app);
        self.nav.connect_show_sidebar_notify(move |s| {
            if let Some(app) = a.upgrade()
                && !s.is_collapsed()
            {
                app.settings.set("show_channels", s.shows_sidebar().into());
            }
        });
        // files dropped on the window
        let drop = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
        let me = Rc::downgrade(self);
        drop.connect_drop(move |_, value, _, _| {
            if let (Some(me), Ok(files)) = (me.upgrade(), value.get::<gdk::FileList>()) {
                dialogs::send_files(&me, files.files());
            }
            true
        });
        tv.add_controller(drop);
        let me = Rc::downgrade(self);
        self.win.connect_close_request(move |win| {
            if let Some(me) = me.upgrade()
                && let Some(app) = me.app()
            {
                let mut geo = app
                    .settings
                    .get("window")
                    .as_object()
                    .cloned()
                    .unwrap_or_default();
                if !win.is_maximized() {
                    let (w, h) = win.default_size();
                    geo.insert("width".into(), w.into());
                    geo.insert("height".into(), h.into());
                }
                geo.insert("maximized".into(), win.is_maximized().into());
                app.settings.set("window", Value::Object(geo));
            }
            glib::Propagation::Proceed
        });
        let me = Rc::downgrade(self);
        self.win.connect_is_active_notify(move |w| {
            if let Some(me) = me.upgrade()
                && w.is_active()
                && let (Some(app), Some(b)) = (me.app(), me.buffer.get())
            {
                app.seen(b);
            }
        });
    }

    /// The sidebar of split, with a strip on its inner edge to drag its width (sign: +1 when
    /// the sidebar is on the left).
    #[allow(clippy::too_many_arguments)]
    fn resizable(
        &self,
        app: &Rc<App>,
        split: &adw::OverlaySplitView,
        child: &gtk::Widget,
        key: &'static str,
        sign: f64,
        lo: i32,
        hi: i32,
    ) -> gtk::Overlay {
        if let Some(w) = app.settings.get(key).as_f64().filter(|w| *w > 0.0) {
            split.set_min_sidebar_width(w);
            split.set_max_sidebar_width(w);
        }
        let handle = gtk::Box::builder()
            .width_request(6)
            .vexpand(true)
            .halign(if sign > 0.0 {
                gtk::Align::End
            } else {
                gtk::Align::Start
            })
            .tooltip_text(tr("Drag to change the width"))
            .build();
        handle.set_cursor_from_name(Some("col-resize"));
        let drag = gtk::GestureDrag::new();
        let state: Rc<RefCell<Option<(f64, i32, (f64, f64), Option<i32>)>>> = Rc::default();
        let win = self.win.clone();
        let where_ = {
            let (handle, win) = (handle.clone(), win.clone());
            move |x: f64, y: f64| {
                handle
                    .compute_point(&win, &graphene::Point::new(x as f32, y as f32))
                    .map_or(x, |p| p.x() as f64)
            }
        };
        let (st, c, w2) = (state.clone(), child.clone(), where_.clone());
        drag.connect_drag_begin(move |_, x, y| {
            *st.borrow_mut() = Some((w2(x, y), c.width(), (x, y), None));
        });
        let (st, sp, win2) = (state.clone(), split.clone(), win.clone());
        drag.connect_drag_update(move |_, dx, dy| {
            let mut s = st.borrow_mut();
            let Some((x0, w0, (sx, sy), last)) = s.as_mut() else {
                return;
            };
            let x = where_(*sx + dx, *sy + dy);
            let top = lo.max(hi.min((win2.width() as f64 * 0.45) as i32));
            let w = ((*w0 as f64 + sign * (x - *x0)) as i32).clamp(lo, top);
            sp.set_min_sidebar_width(w as f64);
            sp.set_max_sidebar_width(w as f64);
            *last = Some(w);
        });
        let (st, a) = (state, Rc::downgrade(app));
        drag.connect_drag_end(move |_, _, _| {
            if let Some((_, _, _, Some(w))) = st.borrow_mut().take()
                && let Some(app) = a.upgrade()
            {
                app.settings.set(key, w.into());
            }
        });
        handle.add_controller(drag);
        let ov = gtk::Overlay::new();
        ov.set_child(Some(child));
        ov.add_overlay(&handle);
        ov
    }

    fn actions(self: &Rc<Self>, app: &Rc<App>) {
        let add = |name: &str, accels: &[&str], f: Box<dyn Fn(&Rc<Window>)>| {
            let a = gio::SimpleAction::new(name, None);
            let me = Rc::downgrade(self);
            a.connect_activate(move |_, _| {
                if let Some(me) = me.upgrade() {
                    f(&me);
                }
            });
            self.win.add_action(&a);
            if !accels.is_empty() {
                app.gtk
                    .set_accels_for_action(&format!("win.{name}"), accels);
            }
        };
        add(
            "find",
            &["<Control>f"],
            Box::new(|w| {
                w.search_bar.set_search_mode(true);
                w.search.grab_focus();
            }),
        );
        {
            let me = Rc::downgrade(self);
            self.search.connect_search_changed(move |_| {
                if let Some(me) = me.upgrade() {
                    me.do_search();
                }
            });
            let me = Rc::downgrade(self);
            let step = move |older: bool| {
                if let Some(me) = me.upgrade() {
                    me.search_step(older);
                }
            };
            let s = step.clone();
            self.search.connect_activate(move |_| s(true));
            let s = step.clone();
            self.search.connect_previous_match(move |_| s(true));
            let s = step.clone();
            self.search.connect_next_match(move |_| s(false));
            let s = step.clone();
            self.search_up_down(move |older| s(older));
            let me = Rc::downgrade(self);
            self.search_bar
                .connect_search_mode_enabled_notify(move |b| {
                    if !b.is_search_mode()
                        && let Some(me) = me.upgrade()
                        && let Some(t) = me.current_text()
                    {
                        t.search_clear();
                    }
                });
        }
        add(
            "toggle-view",
            &["<Control>e"],
            Box::new(|w| w.toggle_view()),
        );
        add(
            "toggle-members",
            &["<Control>p"],
            Box::new(|w| w.members_btn.set_active(!w.members_btn.is_active())),
        );
        add(
            "toggle-channels",
            &["F9"],
            Box::new(|w| w.channels_btn.set_active(!w.channels_btn.is_active())),
        );
        add(
            "mentions",
            &["<Control><Shift>m"],
            Box::new(|w| w.mentions_btn.popup()),
        );
        add(
            "zoom-in",
            &["<Control>plus", "<Control>equal", "<Control>KP_Add"],
            Box::new(|w| w.zoom(1)),
        );
        add(
            "zoom-out",
            &["<Control>minus", "<Control>KP_Subtract"],
            Box::new(|w| w.zoom(-1)),
        );
        add(
            "zoom-reset",
            &["<Control>0", "<Control>KP_0"],
            Box::new(|w| w.zoom(0)),
        );
        add(
            "next-buffer",
            &["<Control>Page_Down", "<Alt>Down"],
            Box::new(|w| w.cycle(1)),
        );
        add(
            "prev-buffer",
            &["<Control>Page_Up", "<Alt>Up"],
            Box::new(|w| w.cycle(-1)),
        );
        add(
            "next-unread",
            &["<Alt>a", "<Control>j"],
            Box::new(|w| w.next_unread()),
        );
        add(
            "focus-entry",
            &["<Control>l"],
            Box::new(|w| {
                w.entry.grab_focus();
            }),
        );
        // the right-clicked buffer (asking clears it), else the current one
        let target = |f: fn(&Rc<Window>, &Rc<App>, u64)| -> Box<dyn Fn(&Rc<Window>)> {
            Box::new(move |w| {
                let b = w.menu_buffer.take().or(w.buffer.get());
                if let (Some(app), Some(b)) = (w.app(), b) {
                    f(w, &app, b);
                }
            })
        };
        add(
            "close-buffer",
            &["<Control>w"],
            target(|_, a, b| a.close_buffer(b)),
        );
        add(
            "toggle-mute",
            &[],
            target(|_, a, b| a.set_muted(b, !a.is_muted(b))),
        );
        add("edit-topic", &[], target(|w, _, b| w.edit_topic(b)));
        add("bans", &[], target(|w, _, b| dialogs::bans(w, b)));
        add("clear-buffer", &[], target(|_, a, b| a.clear_buffer(b)));
        add(
            "connect",
            &[],
            target(|_, a, b| {
                if let Some(n) = a.network_of(b) {
                    a.connect_network(n);
                }
            }),
        );
        add(
            "disconnect",
            &[],
            target(|_, a, b| {
                if let Some(n) = a.network_of(b) {
                    a.disconnect_network(n);
                }
            }),
        );
        add(
            "edit-network",
            &[],
            target(|_, a, b| {
                if let Some(cfg) = a
                    .network_of(b)
                    .and_then(|n| a.config_id_of(n))
                    .and_then(|id| a.settings.network(&id))
                {
                    dialogs::network_dialog(a, Some(cfg), None);
                }
            }),
        );
        add(
            "keys",
            &[],
            target(|_, a, b| {
                if let Some(id) = a.network_of(b).and_then(|n| a.config_id_of(n)) {
                    crate::keys::keys_dialog(a, &id);
                }
            }),
        );
        add(
            "remove-network",
            &[],
            target(|_, a, b| {
                if let Some(n) = a.network_of(b) {
                    dialogs::remove_network(a, n);
                }
            }),
        );
        add("save-comic", &[], target(|w, a, b| w.save_comic(a, b)));
        add(
            "ignored",
            &[],
            target(|_, a, b| {
                if let Some(n) = a.network_of(b) {
                    crate::ignored::dialog(a, n);
                }
            }),
        );
        add(
            "new-room",
            &[],
            target(|_, a, b| {
                if let Some(id) = a.network_of(b).and_then(|n| a.config_id_of(n)) {
                    crate::rooms::new_room_dialog(a, &id);
                }
            }),
        );
        add(
            "join",
            &[],
            target(|w, a, b| {
                let Some(n) = a.network_of(b) else { return };
                if a.is_matrix(n) {
                    if let Some(id) = a.config_id_of(n) {
                        crate::rooms::find_dialog(a, &id);
                    }
                    return;
                }
                if a.is_irc(n) {
                    crate::channels::dialog(a, n);
                    return;
                }
                let a2 = Rc::downgrade(a);
                dialogs::ask(
                    &w.win,
                    &tr("Join a channel"),
                    &trf("Channel on {net}", &[("net", &a.net_name(n))]),
                    "#",
                    &tr("Join"),
                    move |t| {
                        if let Some(a) = a2.upgrade()
                            && !t.is_empty()
                            && t != "#"
                            && let Some(s) = a.server_of(n)
                        {
                            a.send_input(s, &format!("/join {t}"));
                        }
                    },
                );
            }),
        );
        for i in 1..=9usize {
            add(
                &format!("goto-{i}"),
                &[&format!("<Alt>{i}")],
                Box::new(move |w| w.goto(i)),
            );
        }
        let me = Rc::downgrade(self);
        self.bg_action.connect_activate(move |action, param| {
            let Some(me) = me.upgrade() else { return };
            let b = me.menu_buffer.take().or(me.buffer.get());
            if let (Some(app), Some(b), Some(p)) =
                (me.app(), b, param.and_then(|p| p.str().map(String::from)))
            {
                action.set_state(&p.to_variant());
                app.set_background(b, &p);
            }
        });
        self.win.add_action(&self.bg_action);
        app.gtk
            .set_accels_for_action("app.preferences", &["<Control>comma"]);
        let ui = translate_ui(SHORTCUTS_UI);
        if let Some(sw) =
            gtk::Builder::from_string(&ui).object::<gtk::ShortcutsWindow>("help_overlay")
        {
            self.win.set_help_overlay(Some(&sw));
        }
    }

    pub fn present(&self) {
        self.win.present();
    }

    pub fn current(&self) -> Option<u64> {
        self.buffer.get()
    }

    pub fn toast(&self, text: &str) {
        self.toasts
            .add_toast(adw::Toast::builder().title(esc(text)).timeout(4).build());
    }

    fn page(&self, app: &Rc<App>, b: u64) {
        if self.pages.borrow().contains_key(&b) {
            return;
        }
        let stack = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .vexpand(true)
            .hexpand(true)
            .build();
        let text = TextPage::new(app, b);
        stack.add_named(&text.widget, Some("text"));
        let comic = app
            .comics
            .borrow()
            .contains_key(&b)
            .then(|| ComicView::new(app, b));
        if let Some(c) = &comic {
            stack.add_named(&c.widget, Some("comic"));
        }
        self.stack.add_child(&stack);
        self.pages
            .borrow_mut()
            .insert(b, Page { stack, text, comic });
    }

    /// Tell the buffer (Matrix) whether we type: text that is not a command.
    fn tell_typing(&self) {
        let (Some(app), Some(b)) = (self.app(), self.buffer.get()) else {
            return;
        };
        let t = self.entry.text();
        let now = !t.is_empty() && !t.starts_with('/') && app.settings.bool("send_typing");
        if now || self.typing_sent.get() {
            self.typing_sent.set(now);
            app.typing(b, now);
        }
    }

    /// Who is typing in the buffer shown (none: the strip goes).
    pub fn show_typing(&self, nicks: &[String]) {
        let Some(app) = self.app() else { return };
        while let Some(c) = self.typing.first_child() {
            self.typing.remove(&c);
        }
        for n in nicks.iter().take(4) {
            let p = crate::comic::Portrait::new(&app, &app.cast.look_for(n.clone()), 22);
            p.widget.set_tooltip_text(Some(n));
            self.typing.append(&p.widget);
            let cloud = gtk::Label::new(Some("…"));
            cloud.add_css_class("balloon-typing-cloud");
            cloud.set_valign(gtk::Align::Start);
            self.typing.append(&cloud);
        }
        let text = match nicks {
            [] => String::new(),
            [a] => trf("{nick} is typing", &[("nick", a)]),
            [a, b] => trf("{a} and {b} are typing", &[("a", a), ("b", b)]),
            _ => tr("Several people are typing"),
        };
        let l = gtk::Label::new(Some(&text));
        l.add_css_class("dim-label");
        l.add_css_class("caption");
        l.set_margin_start(6);
        self.typing.append(&l);
        self.typing_rev.set_reveal_child(!nicks.is_empty());
    }

    pub fn show_buffer(&self, b: Option<u64>) {
        let Some(app) = self.app() else { return };
        let b = b.filter(|b| app.bufs.borrow().contains_key(b));
        // another window: the search starts again there
        if self.buffer.get() != b
            && self.search_bar.is_search_mode()
            && let Some(t) = self.current_text()
        {
            t.search_clear();
            let me = self.search.clone();
            glib::idle_add_local_once(move || me.emit_by_name::<()>("search-changed", &[]));
        }
        if self.buffer.get() != b
            && self.typing_sent.replace(false)
            && let Some(o) = self.buffer.get()
        {
            app.typing(o, false);
        }
        if self.buffer.get() != b {
            self.end_compose(false);
        }
        let old = self.buffer.replace(b);
        // what was typed stays with its buffer
        if let Some(o) = old
            && old != b
        {
            self.drafts
                .borrow_mut()
                .insert(o, self.entry.text().to_string());
        }
        if old != b {
            let draft = b
                .and_then(|b| self.drafts.borrow_mut().remove(&b))
                .unwrap_or_default();
            self.entry.set_text(&draft);
            self.entry.set_position(-1);
        }
        let Some(b) = b else {
            self.stack.set_visible_child_name("empty");
            self.title.set_title(crate::NAME);
            self.title.set_subtitle("");
            for w in [
                self.input_box.upcast_ref::<gtk::Widget>(),
                self.view_box.upcast_ref(),
                self.members_btn.upcast_ref(),
                self.buf_menu.upcast_ref(),
            ] {
                w.set_sensitive(false);
            }
            self.banner.set_revealed(false);
            self.topic_stack.set_visible_child_name("show");
            self.topic_rev.set_reveal_child(false);
            self.members.show(&app, None);
            self.sidebar.select(&app, None);
            return;
        };
        app.seen(b);
        let kind = app.kind_of(b).unwrap_or(BufferKind::Server);
        self.placeholder(&app, b);
        self.input_box.set_sensitive(true);
        self.buf_menu.set_sensitive(true);
        self.page(&app, b);
        let view = app.view_of(b);
        if let Some(p) = self.pages.borrow().get(&b) {
            p.show(&view);
            self.stack.set_visible_child(&p.stack);
        }
        self.view_box
            .set_sensitive(kind != BufferKind::Server && app.comics.borrow().contains_key(&b));
        self.syncing.set(true);
        if view == "comic" {
            &self.view_comic
        } else {
            &self.view_text
        }
        .set_active(true);
        self.syncing.set(false);
        let channel = kind == BufferKind::Channel;
        self.members_btn.set_sensitive(channel);
        self.split.set_show_sidebar(
            channel && app.settings.get("show_members").as_bool().unwrap_or(true),
        );
        self.members.show(&app, channel.then_some(b));
        let typing = app.typing.borrow().get(&b).cloned().unwrap_or_default();
        self.show_typing(&typing);
        app.opened(b);
        self.update_title();
        self.sidebar.update(&app, b);
        self.sidebar.select(&app, Some(b));
        if self.nav.is_collapsed() {
            // narrow: the list lies over the chat
            self.nav.set_show_sidebar(false);
        }
        let e = self.entry.clone();
        glib::idle_add_local_once(move || {
            e.grab_focus_without_selecting();
        });
    }

    /// What the line to type in says when empty: whom it talks to.
    fn placeholder(&self, app: &App, b: u64) {
        let kind = app.kind_of(b).unwrap_or(BufferKind::Server);
        self.entry
            .set_placeholder_text(Some(&if kind == BufferKind::Server {
                trf(
                    "Command for {name} (e.g. /join #channel)",
                    &[("name", &app.label(b))],
                )
            } else {
                trf("Message {name}", &[("name", &app.title_of(b))])
            }));
    }

    fn update_title(&self) {
        let Some(app) = self.app() else { return };
        let Some(b) = self.buffer.get() else { return };
        // (a Matrix room's name can come after the room)
        self.placeholder(&app, b);
        let Some(network) = app.network_of(b) else {
            return;
        };
        let (kind, joined, topic) = {
            let bufs = app.bufs.borrow();
            let Some(buf) = bufs.get(&b) else { return };
            (buf.info.kind, buf.info.joined, buf.info.topic.clone())
        };
        let (net_name, status, connected, nick) = {
            let nets = app.nets.borrow();
            let n = nets.get(&network);
            (
                n.map(|n| n.info.name.clone()).unwrap_or_default(),
                n.map(|n| n.status.clone()).unwrap_or_default(),
                n.is_some_and(|n| n.connected),
                n.map(|n| n.info.nick.clone()).unwrap_or_default(),
            )
        };
        self.title.set_title(&app.label(b));
        let sub = match kind {
            BufferKind::Channel if joined => {
                let n = app.session.members(b).len();
                if n == 1 {
                    tr("1 person")
                } else {
                    trf("{n} people", &[("n", &n.to_string())])
                }
            }
            BufferKind::Channel => tr("not in the channel"),
            BufferKind::Query => tr("private conversation"),
            BufferKind::Server => status.clone(),
        };
        self.title.set_subtitle(&if kind == BufferKind::Server {
            sub
        } else {
            format!("{net_name} · {sub}")
        });
        let topic = strip(topic);
        self.topic_bar.set_text(&topic);
        let editing = self.topic_stack.visible_child_name().as_deref() == Some("edit");
        if editing && self.topic_buffer.get() != Some(b) {
            self.topic_stack.set_visible_child_name("show");
        }
        let editing = self.topic_stack.visible_child_name().as_deref() == Some("edit");
        self.topic_rev
            .set_reveal_child(!topic.is_empty() || editing);
        self.nick_btn
            .set_label(if nick.is_empty() { "?" } else { &nick });
        let status = if status.is_empty() {
            tr("Disconnected")
        } else {
            status
        };
        if connected && app.is_invite(b) {
            self.banner.set_title(&tr(
                "You are invited. Join to see the room; close it to decline.",
            ));
            self.banner.set_button_label(Some(&tr("Join")));
            self.banner.set_revealed(true);
        } else {
            self.banner.set_title(&trf(
                "{net}: {status}",
                &[("net", &net_name), ("status", &status)],
            ));
            self.banner.set_button_label(Some(&tr("Connect")));
            self.banner.set_revealed(!connected);
        }
        self.me_portrait.set_look(&app.cast.self_look());
    }

    // ------------------------------------------------------------ the topic

    fn edit_topic(&self, b: u64) {
        let Some(app) = self.app() else { return };
        if app.kind_of(b) != Some(BufferKind::Channel) {
            return;
        }
        if self.buffer.get() != Some(b) {
            self.show_buffer(Some(b));
        }
        self.topic_buffer.set(Some(b));
        let tb = self.topic_text.buffer();
        tb.set_text(
            &app.bufs
                .borrow()
                .get(&b)
                .map(|x| x.info.topic.clone())
                .unwrap_or_default(),
        );
        tb.select_range(&tb.end_iter(), &tb.end_iter());
        self.topic_stack.set_visible_child_name("edit");
        self.topic_rev.set_reveal_child(true);
        self.topic_text.grab_focus();
    }

    fn save_topic(&self) {
        let tb = self.topic_text.buffer();
        let text = tb
            .text(&tb.start_iter(), &tb.end_iter(), false)
            .replace('\n', " ")
            .trim()
            .to_string();
        if let (Some(app), Some(b)) = (self.app(), self.topic_buffer.get()) {
            let old = app
                .bufs
                .borrow()
                .get(&b)
                .map(|x| x.info.topic.trim().to_string())
                .unwrap_or_default();
            if text != old {
                app.set_topic(b, &text);
            }
        }
        self.end_topic();
    }

    fn end_topic(&self) {
        self.topic_buffer.set(None);
        self.topic_stack.set_visible_child_name("show");
        self.update_title();
        self.entry.grab_focus_without_selecting();
    }

    // ------------------------------------------------------------ typing

    /// Answer line: what is typed next goes to it.
    pub fn start_reply(&self, buffer: u64, line: &Line) {
        if self.buffer.get() != Some(buffer) {
            return;
        }
        let text: String = strip(line.text.clone()).chars().take(120).collect();
        self.compose_label.set_markup(&format!(
            "{} <span alpha=\"70%\">{}</span>",
            glib::markup_escape_text(&trf("Answering {nick}:", &[("nick", &line.nick)])),
            glib::markup_escape_text(&text)
        ));
        *self.compose.borrow_mut() = Some(Compose::Reply {
            buffer,
            msgid: line.msgid.clone(),
        });
        self.compose_rev.set_reveal_child(true);
        self.entry.grab_focus();
    }

    /// Change our own line: its text in the message line, Enter sends the new one.
    pub fn start_edit(&self, buffer: u64, line: &Line) {
        if self.buffer.get() != Some(buffer) {
            return;
        }
        self.compose_label
            .set_text(&tr("Changing your message (Escape to stop)"));
        *self.compose.borrow_mut() = Some(Compose::Edit {
            buffer,
            msgid: line.msgid.clone(),
        });
        self.compose_rev.set_reveal_child(true);
        self.entry.set_text(&strip(line.text.clone()));
        self.entry.grab_focus();
        self.entry.set_position(-1);
    }

    /// Stop answering or changing; clear: the changed text goes too.
    fn end_compose(&self, clear: bool) {
        let was = self.compose.borrow_mut().take();
        self.compose_rev.set_reveal_child(false);
        if clear && matches!(was, Some(Compose::Edit { .. })) {
            self.entry.set_text("");
        }
    }

    fn on_enter(&self) {
        let text = self.entry.text().to_string();
        let (Some(app), Some(b)) = (self.app(), self.buffer.get()) else {
            return;
        };
        if text.trim().is_empty() {
            return;
        }
        let compose = self.compose.borrow_mut().take();
        if let Some(c) = compose {
            self.compose_rev.set_reveal_child(false);
            let one = text.replace(['\r', '\n'], " ");
            match c {
                Compose::Reply { buffer, msgid } if buffer == b => {
                    self.entry.set_text("");
                    app.reply(b, &msgid, one.trim());
                    return;
                }
                Compose::Edit { buffer, msgid } if buffer == b => {
                    self.entry.set_text("");
                    app.edit(b, &msgid, one.trim());
                    return;
                }
                _ => {}
            }
        }
        {
            let mut hist = self.history.borrow_mut();
            let h = hist.entry(b).or_default();
            h.push(text.clone());
            let n = h.len();
            if n > 200 {
                h.drain(..n - 200);
            }
            self.hpos.borrow_mut().insert(b, h.len());
        }
        self.entry.set_text("");
        // more than one line pasted: each its own message
        for line in text
            .replace('\r', "")
            .split('\n')
            .filter(|l| !l.trim().is_empty())
        {
            app.send_input(b, line);
        }
    }

    fn on_key(&self, key: gdk::Key, state: gdk::ModifierType) -> bool {
        let Some(b) = self.buffer.get() else {
            return false;
        };
        let mods = state
            & (gdk::ModifierType::CONTROL_MASK
                | gdk::ModifierType::ALT_MASK
                | gdk::ModifierType::SHIFT_MASK);
        match key {
            gdk::Key::Up | gdk::Key::Down if mods.is_empty() => {
                let hist = self.history.borrow();
                let Some(h) = hist.get(&b).filter(|h| !h.is_empty()) else {
                    return true;
                };
                let pos = self.hpos.borrow().get(&b).copied().unwrap_or(h.len());
                let pos = if key == gdk::Key::Up {
                    pos.saturating_sub(1)
                } else {
                    (pos + 1).min(h.len())
                };
                self.hpos.borrow_mut().insert(b, pos);
                self.entry.set_text(h.get(pos).map_or("", String::as_str));
                self.entry.set_position(-1);
                true
            }
            gdk::Key::Page_Up | gdk::Key::Page_Down if mods.is_empty() => {
                self.page_scroll(if key == gdk::Key::Page_Up { -1.0 } else { 1.0 });
                true
            }
            gdk::Key::Tab if mods.is_empty() => {
                self.complete();
                true
            }
            gdk::Key::Escape if self.compose.borrow().is_some() => {
                self.end_compose(true);
                true
            }
            gdk::Key::v | gdk::Key::V if mods == gdk::ModifierType::CONTROL_MASK => {
                self.paste_file()
            }
            _ => false,
        }
    }

    fn page_scroll(&self, d: f64) {
        if let Some(p) = self.buffer.get().and_then(|b| {
            self.pages
                .borrow()
                .get(&b)
                .map(|p| (p.text.clone(), p.comic_shown().cloned()))
        }) {
            match p {
                (_, Some(c)) => c.page(d),
                (t, None) => t.page(d),
            }
        }
    }

    /// Ctrl+V with files or a picture on the clipboard: offer to send them. Text pastes as usual.
    fn paste_file(&self) -> bool {
        let cb = self.entry.clipboard();
        let f = cb.formats();
        let me = self.app().and_then(|a| a.window());
        let Some(me) = me else { return false };
        if f.contains_type(gdk::FileList::static_type()) && f.contain_mime_type("text/uri-list") {
            cb.read_value_async(
                gdk::FileList::static_type(),
                glib::Priority::DEFAULT,
                gio::Cancellable::NONE,
                move |r| {
                    if let Ok(v) = r
                        && let Ok(files) = v.get::<gdk::FileList>()
                    {
                        let files: Vec<gio::File> = files
                            .files()
                            .into_iter()
                            .filter(|f| f.path().is_some())
                            .collect();
                        dialogs::send_files(&me, files);
                    }
                },
            );
            return true;
        }
        if f.contains_type(gdk::Texture::static_type()) && !f.contain_mime_type("text/plain") {
            cb.read_texture_async(gio::Cancellable::NONE, move |r| {
                if let Ok(Some(t)) = r {
                    dialogs::send_picture(&me, &t);
                }
            });
            return true;
        }
        false
    }

    fn channels(&self, app: &App, network: u64, lw: &str) -> Vec<String> {
        let mut v: Vec<String> = app
            .bufs
            .borrow()
            .values()
            .filter(|b| {
                b.info.network == network
                    && b.info.kind == BufferKind::Channel
                    && b.info.name.to_lowercase().starts_with(lw)
            })
            .map(|b| b.info.name.clone())
            .collect();
        v.sort_by_key(|n| n.to_lowercase());
        v.dedup();
        v
    }

    /// People here whose nick starts with lw: who spoke last first, then the rest A-Z.
    fn nicks(&self, app: &App, b: u64, network: u64, lw: &str) -> Vec<String> {
        let members = app.session.members(b);
        let is_member = |n: &str| members.iter().any(|m| m.nick.eq_ignore_ascii_case(n));
        let mut recent: Vec<String> = Vec::new();
        for line in app.lines(b, 300).iter().rev() {
            if !line.nick.is_empty() && !recent.contains(&line.nick) && is_member(&line.nick) {
                recent.push(line.nick.clone());
            }
        }
        let mut others: Vec<String> = members
            .iter()
            .map(|m| m.nick.clone())
            .filter(|n| !recent.contains(n))
            .collect();
        others.sort_by_key(|n| n.to_lowercase());
        if app.kind_of(b) == Some(BufferKind::Query) {
            others.push(app.name_of(b));
        }
        recent
            .into_iter()
            .chain(others)
            .filter(|n| n.to_lowercase().starts_with(lw) && !app.is_self(network, n))
            .collect()
    }

    /// /topic <Tab> (or /topic #channel <Tab>) fills in the current topic, to edit it.
    fn complete_topic(&self, app: &App, b: u64, text: &str, pos: usize) -> bool {
        let head = &text[..pos];
        let parts: Vec<&str> = head.split_whitespace().collect();
        if !head.ends_with(' ')
            || parts.is_empty()
            || parts[0].to_lowercase() != "/topic"
            || parts.len() > 2
            || !text[pos..].trim().is_empty()
        {
            return false;
        }
        let Some(network) = app.network_of(b) else {
            return false;
        };
        let target = if parts.len() == 2 {
            let l = app.lower(network, parts[1]);
            app.bufs
                .borrow()
                .values()
                .find(|x| x.info.network == network && app.lower(network, &x.info.name) == l)
                .map(|x| x.info.id)
        } else {
            Some(b)
        };
        let Some(t) = target else { return false };
        let topic = app
            .bufs
            .borrow()
            .get(&t)
            .filter(|x| x.info.kind == BufferKind::Channel)
            .map(|x| x.info.topic.clone());
        let Some(topic) = topic.filter(|t| !t.is_empty()) else {
            return false;
        };
        self.completing_now.set(true);
        self.entry.set_text(&format!("{head}{topic}"));
        self.completing_now.set(false);
        self.entry.set_position(-1);
        true
    }

    fn complete(&self) {
        let (Some(app), Some(b)) = (self.app(), self.buffer.get()) else {
            return;
        };
        let Some(network) = app.network_of(b) else {
            return;
        };
        let text = self.entry.text().to_string();
        // positions in chars (the entry's) and bytes (the text's)
        let pos_c = self.entry.position().max(0) as usize;
        let pos = text
            .char_indices()
            .nth(pos_c)
            .map_or(text.len(), |(i, _)| i);
        // a Tab that had only one thing to fill in ("/op" -> "/op ") goes on with what comes next
        if self
            .completing
            .borrow()
            .as_ref()
            .is_some_and(|c| c.cands.len() == 1)
        {
            self.completing.borrow_mut().take();
        }
        if self.completing.borrow().is_none() {
            if self.complete_topic(&app, b, &text, pos) {
                return;
            }
            let start = text[..pos]
                .char_indices()
                .rev()
                .find(|(_, c)| c.is_whitespace())
                .map_or(0, |(i, c)| i + c.len_utf8());
            let word = &text[start..pos];
            let lw = word.to_lowercase();
            let isup = app.isupport(network);
            let cands = if word.is_empty() {
                let words: Vec<&str> = text[..pos].split_whitespace().collect();
                let Some(cmd) = words
                    .first()
                    .filter(|w| w.starts_with('/'))
                    .map(|w| w.to_lowercase())
                else {
                    return;
                };
                if !text[pos..].trim().is_empty() {
                    return;
                }
                if CHANNEL_ARGS.contains(&cmd.as_str()) && words.len() == 1 {
                    self.channels(&app, network, &lw)
                } else if MANY_NICKS.contains(&cmd.as_str())
                    || (NICK_ARGS.contains(&cmd.as_str()) && words.len() == 1)
                {
                    let taken: Vec<String> = words[1..].iter().map(|w| w.to_lowercase()).collect();
                    self.nicks(&app, b, network, &lw)
                        .into_iter()
                        .filter(|n| !taken.contains(&n.to_lowercase()))
                        .collect()
                } else {
                    return;
                }
            } else if word.starts_with('/') && start == 0 {
                COMMANDS
                    .iter()
                    .filter(|c| c.starts_with(&lw))
                    .map(|c| c.to_string())
                    .collect()
            } else if isup
                .as_ref()
                .is_some_and(|i| i.is_channel(word.to_string()))
            {
                self.channels(&app, network, &lw)
            } else {
                self.nicks(&app, b, network, &lw)
            };
            if cands.is_empty() {
                return;
            }
            *self.completing.borrow_mut() = Some(Completing {
                start,
                before: text[..start].to_string(),
                after: text[pos..].to_string(),
                cands,
                i: usize::MAX,
            });
        }
        let mut c = self.completing.borrow_mut();
        let Some(c) = c.as_mut() else { return };
        c.i = if c.i == usize::MAX {
            0
        } else {
            (c.i + 1) % c.cands.len()
        };
        let mut word = c.cands[c.i].clone();
        if !word.starts_with(['/', '#', '&']) && c.start == 0 {
            word += ": ";
        } else if !c.after.starts_with(' ') {
            word += " ";
        }
        let new = format!("{}{word}{}", c.before, c.after);
        let at = (c.before.chars().count() + word.chars().count()) as i32;
        self.completing_now.set(true);
        self.entry.set_text(&new);
        self.entry.set_position(at);
        self.completing_now.set(false);
    }

    fn ask_nick(&self) {
        let (Some(app), Some(b)) = (self.app(), self.buffer.get()) else {
            return;
        };
        let Some(network) = app.network_of(b) else {
            return;
        };
        let a = Rc::downgrade(&app);
        dialogs::ask(
            &self.win,
            &tr("Change nickname"),
            &trf(
                "Your new nickname on {net}",
                &[("net", &app.net_name(network))],
            ),
            &app.my_nick(network),
            &tr("Change"),
            move |nick| {
                if let Some(app) = a.upgrade()
                    && let Some(n) = nick.split_whitespace().next()
                    && let Some(s) = app.server_of(network)
                {
                    app.send_input(s, &format!("/nick {n}"));
                }
            },
        );
    }

    fn choose_files(self: &Rc<Self>) {
        if self.buffer.get().is_none() {
            return;
        }
        let d = gtk::FileDialog::builder().title(tr("Send a file")).build();
        let me = Rc::downgrade(self);
        d.open_multiple(Some(&self.win), gio::Cancellable::NONE, move |r| {
            if let (Some(me), Ok(files)) = (me.upgrade(), r) {
                let files: Vec<gio::File> = (0..files.n_items())
                    .filter_map(|i| files.item(i).and_downcast())
                    .collect();
                dialogs::send_files(&me, files);
            }
        });
    }

    /// Put an uploaded file's link in the message line of the buffer it was meant for.
    pub fn put_link(&self, b: u64, url: &str) {
        if self.buffer.get() == Some(b) {
            let text = self.entry.text().to_string();
            let pos_c = self.entry.position().max(0) as usize;
            let pos = text
                .char_indices()
                .nth(pos_c)
                .map_or(text.len(), |(i, _)| i);
            let space = if pos == 0 || text[..pos].ends_with(' ') {
                ""
            } else {
                " "
            };
            let ins = format!("{space}{url} ");
            self.entry
                .set_text(&format!("{}{ins}{}", &text[..pos], &text[pos..]));
            self.entry
                .set_position((pos_c + ins.chars().count()) as i32);
            self.entry.grab_focus();
        } else {
            let mut d = self.drafts.borrow_mut();
            let draft = d.entry(b).or_default();
            if !draft.is_empty() && !draft.ends_with(' ') {
                draft.push(' ');
            }
            draft.push_str(url);
            draft.push(' ');
            if let Some(app) = self.app() {
                self.toast(&trf(
                    "The link is in the message line of {name}",
                    &[("name", &app.label(b))],
                ));
            }
        }
    }

    // ------------------------------------------------------------ views, zoom, moving around

    fn on_view_toggled(&self) {
        if self.syncing.get() {
            return;
        }
        let (Some(app), Some(b)) = (self.app(), self.buffer.get()) else {
            return;
        };
        let view = if self.view_comic.is_active() {
            "comic"
        } else {
            "text"
        };
        app.set_view(b, view);
        if let Some(p) = self.pages.borrow().get(&b) {
            p.show(view);
        }
    }

    fn toggle_view(&self) {
        if self.view_box.is_sensitive() {
            if self.view_comic.is_active() {
                &self.view_text
            } else {
                &self.view_comic
            }
            .set_active(true);
        }
    }

    fn zoom_view_is_comic(&self) -> bool {
        self.buffer.get().is_some_and(|b| {
            self.pages
                .borrow()
                .get(&b)
                .is_some_and(|p| p.comic_shown().is_some())
        })
    }

    /// Bigger (1), smaller (-1) or back to normal (0): the letters of the text view, or the
    /// number of comic panels side by side.
    fn zoom(&self, step: i32) {
        let Some(app) = self.app() else { return };
        let s = &app.settings;
        if self.zoom_view_is_comic() {
            let n = s.get("comic_panels_per_row").as_f64().unwrap_or(2.0) as i32;
            let n = if step == 0 { 2 } else { (n - step).clamp(1, 6) };
            s.set("comic_panels_per_row", n.into());
        } else {
            let font = s.str("text_font");
            let mut fd = pango::FontDescription::from_string(if font.is_empty() {
                "Monospace 11"
            } else {
                &font
            });
            let size = if fd.size() > 0 {
                fd.size() as f64 / pango::SCALE as f64
            } else {
                TEXT_SIZE
            };
            let size = if step == 0 {
                TEXT_SIZE
            } else {
                (size.round() + step as f64).clamp(6.0, 32.0)
            };
            fd.set_size((size * pango::SCALE as f64) as i32);
            s.set("text_font", fd.to_string().into());
        }
        app.restyle();
        if let Some(l) = &*self.zoom_label.borrow() {
            l.set_label(&self.zoom_text());
        }
    }

    fn zoom_text(&self) -> String {
        let Some(app) = self.app() else {
            return String::new();
        };
        let s = &app.settings;
        if self.zoom_view_is_comic() {
            let n = s.get("comic_panels_per_row").as_f64().unwrap_or(2.0) as i32;
            return trf("{n} per row", &[("n", &n.to_string())]);
        }
        let font = s.str("text_font");
        let fd = pango::FontDescription::from_string(if font.is_empty() {
            "Monospace 11"
        } else {
            &font
        });
        let size = if fd.size() > 0 {
            fd.size() as f64 / pango::SCALE as f64
        } else {
            TEXT_SIZE
        };
        format!("{}%", (size / TEXT_SIZE * 100.0).round())
    }

    fn zoom_row(&self) -> gtk::Box {
        let bx = gtk::Box::builder()
            .spacing(6)
            .halign(gtk::Align::Center)
            .margin_start(6)
            .margin_end(6)
            .build();
        let out = gtk::Button::builder()
            .icon_name("zoom-out-symbolic")
            .action_name("win.zoom-out")
            .tooltip_text(tr("Smaller (Ctrl+−)"))
            .build();
        let inn = gtk::Button::builder()
            .icon_name("zoom-in-symbolic")
            .action_name("win.zoom-in")
            .tooltip_text(tr("Bigger (Ctrl++)"))
            .build();
        let label = gtk::Button::builder()
            .label(self.zoom_text())
            .action_name("win.zoom-reset")
            .tooltip_text(tr("Normal size (Ctrl+0)"))
            .width_request(96)
            .build();
        for b in [&out, &label, &inn] {
            b.add_css_class("flat");
        }
        out.add_css_class("circular");
        inn.add_css_class("circular");
        bx.append(&out);
        bx.append(&label);
        bx.append(&inn);
        *self.zoom_label.borrow_mut() = Some(label);
        bx
    }

    fn cycle(&self, d: i32) {
        let Some(app) = self.app() else { return };
        let bs = app.ordered();
        if bs.is_empty() {
            return;
        }
        let i = self
            .buffer
            .get()
            .and_then(|b| bs.iter().position(|x| *x == b))
            .map_or(-1, |i| i as i32);
        let n = bs.len() as i32;
        self.show_buffer(Some(bs[((i + d) % n + n) as usize % bs.len()]));
    }

    fn goto(&self, n: usize) {
        if let Some(app) = self.app()
            && let Some(b) = app.ordered().get(n - 1)
        {
            self.show_buffer(Some(*b));
        }
    }

    fn next_unread(&self) {
        let Some(app) = self.app() else { return };
        let bs = app.ordered();
        let i = self
            .buffer
            .get()
            .and_then(|b| bs.iter().position(|x| *x == b))
            .map_or(0, |i| i + 1);
        let order: Vec<u64> = bs[i.min(bs.len())..]
            .iter()
            .chain(&bs[..i.min(bs.len())])
            .copied()
            .collect();
        let bufs = app.bufs.borrow();
        let pick = order
            .iter()
            .find(|b| bufs.get(b).is_some_and(|x| x.highlights > 0))
            .or_else(|| {
                order
                    .iter()
                    .find(|b| bufs.get(b).is_some_and(|x| x.unread > 0))
            })
            .copied();
        drop(bufs);
        if pick.is_some() {
            self.show_buffer(pick);
        }
    }

    // ------------------------------------------------------------ menus

    /// The text view of the window shown.
    fn current_text(&self) -> Option<Rc<TextPage>> {
        let b = self.buffer.get()?;
        self.pages.borrow().get(&b).map(|p| p.text.clone())
    }

    /// The up and down buttons of the search bar: older and newer matches.
    fn search_up_down(&self, f: impl Fn(bool) + Clone + 'static) {
        let row = self.search_bar.child().and_downcast::<gtk::Box>();
        let Some(row) = row else { return };
        let mut c = row.first_child();
        let mut n = 0;
        while let Some(w) = c {
            if let Some(b) = w.downcast_ref::<gtk::Button>() {
                let f = f.clone();
                let older = n == 0;
                b.connect_clicked(move |_| f(older));
                n += 1;
            }
            c = w.next_sibling();
        }
    }

    /// Search the text of the window shown for what the search bar says (the text view,
    /// where the matches can be marked).
    fn do_search(&self) {
        let Some(t) = self.current_text() else { return };
        let q = self.search.text().to_string();
        if !q.is_empty() && self.view_comic.is_active() {
            self.view_text.set_active(true);
        }
        let n = t.search(&q);
        self.search_count.set_label(&match (q.is_empty(), n) {
            (true, _) => String::new(),
            (false, 0) => tr("Not found"),
            (false, n) => trf("{n} found", &[("n", &n.to_string())]),
        });
    }

    fn search_step(&self, older: bool) {
        if let Some(t) = self.current_text() {
            t.search_step(&self.search.text(), older);
        }
    }

    /// The comic panels in view of buffer b, as a picture.
    pub fn comic_picture(&self, b: u64) -> Option<gdk::MemoryTexture> {
        let comic = self.pages.borrow().get(&b).and_then(|p| p.comic.clone())?;
        let mut pic = comic.picture_of_view()?;
        let (w, h, stride) = (pic.width(), pic.height(), pic.stride() as usize);
        let data = pic.data().map(|d| glib::Bytes::from(&d[..])).ok()?;
        Some(gdk::MemoryTexture::new(
            w,
            h,
            gdk::MemoryFormat::B8g8r8x8,
            &data,
            stride,
        ))
    }

    /// The comic panels in view, saved as a PNG where the user says.
    pub fn save_comic(&self, app: &App, b: u64) {
        let Some(pic) = self.comic_picture(b) else {
            return;
        };
        let name: String = app
            .title_of(b)
            .chars()
            .map(|c| {
                if c == '/' || c == '\\' || c.is_control() {
                    '_'
                } else {
                    c
                }
            })
            .collect();
        let d = gtk::FileDialog::builder()
            .title(tr("Save the comic as a picture"))
            .initial_name(format!("{name}.png"))
            .build();
        let toasts = self.toasts.clone();
        d.save(Some(&self.win), gio::Cancellable::NONE, move |r| {
            let Ok(f) = r else { return };
            let Some(path) = f.path() else { return };
            let ok = pic.save_to_png(&path).map_err(|e| e.to_string());
            let msg = match ok {
                Ok(()) => trf(
                    "{name} saved",
                    &[(
                        "name",
                        &path.file_name().unwrap_or_default().to_string_lossy(),
                    )],
                ),
                Err(e) => trf("Could not save the picture: {e}", &[("e", &e)]),
            };
            toasts.add_toast(adw::Toast::new(&msg));
        });
    }

    fn buffer_menu_model(&self, app: &App, b: u64) -> gio::Menu {
        let m = gio::Menu::new();
        let zoom = gio::MenuItem::new(None, None);
        zoom.set_attribute_value("custom", Some(&"zoom".to_variant()));
        let z = gio::Menu::new();
        z.append_item(&zoom);
        m.append_section(None, &z);
        let kind = app.kind_of(b).unwrap_or(BufferKind::Server);
        if kind != BufferKind::Server && app.comics.borrow().contains_key(&b) {
            let bgm = gio::Menu::new();
            for name in app.art.backgrounds() {
                bgm.append(
                    Some(&capitalize(&name)),
                    Some(&format!("win.background::{name}")),
                );
            }
            let sec = gio::Menu::new();
            sec.append_submenu(Some(&tr("Background")), &bgm);
            sec.append(
                Some(&tr("Save the comic as a picture…")),
                Some("win.save-comic"),
            );
            if kind == BufferKind::Channel {
                sec.append(Some(&tr("Change topic…")), Some("win.edit-topic"));
                sec.append(Some(&tr("Bans…")), Some("win.bans"));
            }
            sec.append(
                Some(&if app.is_muted(b) {
                    tr("Unmute")
                } else {
                    tr("Mute")
                }),
                Some("win.toggle-mute"),
            );
            sec.append(Some(&tr("Clear")), Some("win.clear-buffer"));
            sec.append(
                Some(&if kind == BufferKind::Channel {
                    tr("Leave and close")
                } else {
                    tr("Close")
                }),
                Some("win.close-buffer"),
            );
            m.append_section(None, &sec);
        }
        let Some(network) = app.network_of(b) else {
            return m;
        };
        let net = gio::Menu::new();
        if app.is_matrix(network) {
            net.append(Some(&tr("Find a room…")), Some("win.join"));
            net.append(Some(&tr("New room…")), Some("win.new-room"));
        } else {
            net.append(Some(&tr("Join a channel…")), Some("win.join"));
        }
        if app.is_matrix(network) || app.is_irc(network) {
            net.append(Some(&tr("Ignored people…")), Some("win.ignored"));
        }
        if app.is_connected(network) {
            net.append(Some(&tr("Disconnect")), Some("win.disconnect"));
        } else {
            net.append(Some(&tr("Connect")), Some("win.connect"));
        }
        net.append(Some(&tr("Edit network…")), Some("win.edit-network"));
        if app.is_matrix(network) {
            net.append(Some(&tr("Encryption…")), Some("win.keys"));
        }
        net.append(Some(&tr("Remove network")), Some("win.remove-network"));
        m.append_section(Some(&app.net_name(network)), &net);
        m
    }

    fn open_buf_menu(&self) {
        let (Some(app), Some(b)) = (self.app(), self.buffer.get()) else {
            return;
        };
        self.menu_buffer.set(None);
        self.bg_action.set_state(&app.background_of(b).to_variant());
        let model = self.buffer_menu_model(&app, b);
        // the same popover: a new one would not open
        match self.buf_menu.popover().and_downcast::<gtk::PopoverMenu>() {
            Some(p) => p.set_menu_model(Some(&model)),
            None => self.buf_menu.set_menu_model(Some(&model)),
        }
        if let Some(p) = self.buf_menu.popover().and_downcast::<gtk::PopoverMenu>() {
            p.add_child(&self.zoom_row(), "zoom");
        }
    }

    /// A popover menu at (x, y) of `over` (on parent, not the list: a list box takes every
    /// child for a row).
    fn popup_at(
        parent: &impl IsA<gtk::Widget>,
        over: &impl IsA<gtk::Widget>,
        model: &gio::Menu,
        x: f64,
        y: f64,
    ) {
        let menu = gtk::PopoverMenu::from_model(Some(model));
        menu.set_parent(parent);
        let p = over.compute_point(parent, &graphene::Point::new(x as f32, y as f32));
        let (px, py) = p.map_or((x, y), |p| (p.x() as f64, p.y() as f64));
        menu.set_pointing_to(Some(&gdk::Rectangle::new(px as i32, py as i32, 1, 1)));
        menu.set_has_arrow(false);
        menu.connect_closed(|m| {
            let m = m.clone();
            glib::idle_add_local_once(move || m.unparent());
        });
        menu.popup();
    }

    fn sidebar_menu(&self, x: f64, y: f64) {
        let Some(app) = self.app() else { return };
        let Some(b) = self
            .sidebar
            .list
            .row_at_y(y as i32)
            .and_then(|r| Sidebar::buffer_of(&r))
        else {
            return;
        };
        let model = self.buffer_menu_model(&app, b);
        self.menu_buffer.set(Some(b));
        self.bg_action.set_state(&app.background_of(b).to_variant());
        Self::popup_at(&self.sidebar.widget, &self.sidebar.list, &model, x, y);
    }

    /// What you can do to someone: talk, whois; and as an operator op, voice, kick, ban.
    fn member_menu(self: &Rc<Self>, x: f64, y: f64) {
        let (Some(app), Some(b)) = (self.app(), self.buffer.get()) else {
            return;
        };
        let Some(row) = self.members.list.row_at_y(y as i32) else {
            return;
        };
        let nick = Members::nick_of(&row);
        let Some(network) = app.network_of(b) else {
            return;
        };
        let group = gio::SimpleActionGroup::new();
        let act = |name: &str, f: Box<dyn Fn(&Rc<Window>, &Rc<App>)>| {
            let a = gio::SimpleAction::new(name, None);
            let me = Rc::downgrade(self);
            a.connect_activate(move |_, _| {
                if let Some(me) = me.upgrade()
                    && let Some(app) = me.app()
                {
                    f(&me, &app);
                }
            });
            group.add_action(&a);
        };
        let n = nick.clone();
        act("query", Box::new(move |_, a| a.open_query(network, &n)));
        let ignored = app.is_ignored(b, &nick);
        let n = nick.clone();
        act("ignore", Box::new(move |_, a| a.ignore(b, &n, !ignored)));
        for cmd in ["whois", "op", "deop", "voice", "devoice"] {
            let n = nick.clone();
            act(
                cmd,
                Box::new(move |_, a| a.send_input(b, &format!("/{cmd} {n}"))),
            );
        }
        for (name, kick, ban) in [
            ("kick", true, false),
            ("ban", false, true),
            ("kickban", true, true),
        ] {
            let n = nick.clone();
            act(
                name,
                Box::new(move |w, _| dialogs::kick_ban(w, b, &n, kick, ban)),
            );
        }
        self.members
            .widget
            .insert_action_group("member", Some(&group));
        let m = gio::Menu::new();
        let talk = gio::Menu::new();
        if !app.is_self(network, &nick) {
            talk.append(Some(&tr("Private message")), Some("member.query"));
        }
        talk.append(Some(&tr("Who is this? (whois)")), Some("member.whois"));
        m.append_section(Some(&nick), &talk);
        if !app.is_self(network, &nick) {
            let block = gio::Menu::new();
            block.append(
                Some(&tr(if ignored { "Stop ignoring" } else { "Ignore" })),
                Some("member.ignore"),
            );
            m.append_section(None, &block);
        }
        let isup = app.isupport(network);
        let chars = isup.as_ref().map_or("@+".to_string(), |i| i.prefix_chars());
        let op_rank = chars.find('%').or_else(|| chars.find('@')).unwrap_or(0) as u32;
        let members = app.session.members(b);
        let find = |n: &str| {
            let l = app.lower(network, n);
            members
                .iter()
                .find(|m| app.lower(network, &m.nick) == l)
                .cloned()
        };
        let me = find(&app.my_nick(network));
        if let (Some(me), Some(isup)) = (me, &isup)
            && isup.rank(me.prefix.clone()) <= op_rank
        {
            let has = find(&nick).map(|m| m.prefix).unwrap_or_default();
            let mode = gio::Menu::new();
            if has.contains('@') {
                mode.append(Some(&tr("Take operator")), Some("member.deop"));
            } else {
                mode.append(Some(&tr("Make operator")), Some("member.op"));
            }
            if has.contains('+') {
                mode.append(Some(&tr("Take voice")), Some("member.devoice"));
            } else {
                mode.append(Some(&tr("Give voice")), Some("member.voice"));
            }
            m.append_section(None, &mode);
            if !app.is_self(network, &nick) {
                let out = gio::Menu::new();
                out.append(Some(&tr("Kick…")), Some("member.kick"));
                out.append(Some(&tr("Ban…")), Some("member.ban"));
                out.append(Some(&tr("Kick and ban…")), Some("member.kickban"));
                m.append_section(None, &out);
            }
        }
        Self::popup_at(&self.members.widget, &self.members.list, &m, x, y);
    }

    // ------------------------------------------------------------ mentions

    pub fn mentions_changed(&self) {
        let Some(app) = self.app() else { return };
        let n = app.mentions_unseen.get();
        self.mentions_badge
            .set_label(&if n < 100 { n.to_string() } else { "99+".into() });
        self.mentions_badge.set_visible(n > 0);
        if self.mentions_btn.popover().is_some_and(|p| p.is_visible()) {
            self.fill_mentions();
        }
    }

    fn fill_mentions(&self) {
        let Some(app) = self.app() else { return };
        app.mentions_unseen.set(0);
        self.mentions_badge.set_visible(false);
        self.mentions_list.remove_all();
        let th = text_theme(&app.settings.str("text_theme"));
        let dark = adw::StyleManager::default().is_dark();
        let mentions = app.mentions.borrow();
        let live: Vec<&crate::app::Mention> = mentions
            .iter()
            .rev()
            .filter(|m| app.bufs.borrow().contains_key(&m.buffer))
            .take(100)
            .collect();
        self.mentions_clear.set_sensitive(!live.is_empty());
        let today = glib::DateTime::now_local().ok().map(|d| {
            d.format("%Y%m%d")
                .map(|s| s.to_string())
                .unwrap_or_default()
        });
        for m in live {
            let row = gtk::ListBoxRow::new();
            row.set_widget_name(&format!("{}:{}", m.buffer, m.line.id));
            let bx = gtk::Box::builder()
                .orientation(gtk::Orientation::Vertical)
                .spacing(2)
                .margin_top(4)
                .margin_bottom(4)
                .build();
            let wh = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            let net = app
                .network_of(m.buffer)
                .map(|n| app.net_name(n))
                .unwrap_or_default();
            let place = gtk::Label::builder()
                .label(format!("{} · {net}", app.label(m.buffer)))
                .xalign(0.0)
                .hexpand(true)
                .ellipsize(pango::EllipsizeMode::End)
                .build();
            place.add_css_class("caption-heading");
            let d = glib::DateTime::from_unix_local(m.line.time as i64).ok();
            let same_day = d
                .as_ref()
                .and_then(|d| d.format("%Y%m%d").ok())
                .map(|s| s.to_string())
                == today;
            let fmt = if same_day { "%H:%M" } else { "%d-%m %H:%M" };
            let when = gtk::Label::builder()
                .label(
                    d.and_then(|d| d.format(fmt).ok())
                        .map(|s| s.to_string())
                        .unwrap_or_default(),
                )
                .xalign(1.0)
                .build();
            when.add_css_class("caption");
            when.add_css_class("dim-label");
            wh.append(&place);
            wh.append(&when);
            let mut nick = esc(&m.line.nick);
            if app.settings.bool("nick_colors") && !m.line.nick.is_empty() {
                nick = format!(
                    "<span foreground=\"{}\">{nick}</span>",
                    th.nick_color(&m.line.nick, dark)
                );
            }
            let msg = gtk::Label::builder()
                .use_markup(true)
                .xalign(0.0)
                .wrap(true)
                .wrap_mode(pango::WrapMode::WordChar)
                .lines(3)
                .ellipsize(pango::EllipsizeMode::End)
                .max_width_chars(48)
                .label(format!(
                    "<b>{nick}</b>  {}",
                    esc(&strip(m.line.text.clone()))
                ))
                .build();
            bx.append(&wh);
            bx.append(&msg);
            row.set_child(Some(&bx));
            self.mentions_list.append(&row);
        }
    }

    fn on_mention(&self, row: &gtk::ListBoxRow) {
        let name = row.widget_name();
        let Some((b, line)) = name.split_once(':') else {
            return;
        };
        let (Ok(b), Ok(line)) = (b.parse::<u64>(), line.parse::<u64>()) else {
            return;
        };
        self.mentions_btn.popdown();
        self.show_buffer(Some(b));
        let Some(app) = self.app() else { return };
        let me = app.window();
        let seq = app.mention_panels.borrow().get(&line).copied();
        glib::timeout_add_local_once(std::time::Duration::from_millis(150), move || {
            let Some(me) = me else { return };
            let pages = me.pages.borrow();
            let Some(p) = pages.get(&b) else { return };
            // its panel in the comic, else the line itself
            if let (Some(c), Some(seq)) = (p.comic_shown(), seq)
                && c.show_panel(seq)
            {
                return;
            }
            p.text.show_line(line);
        });
    }

    // ------------------------------------------------------------ what the app tells

    pub fn buffers_changed(&self) {
        let Some(app) = self.app() else { return };
        let gone: Vec<u64> = self
            .pages
            .borrow()
            .keys()
            .filter(|b| !app.bufs.borrow().contains_key(b))
            .copied()
            .collect();
        for b in gone {
            self.drop_page(b);
        }
        self.sidebar.rebuild(&app, self.buffer.get());
        if self
            .buffer
            .get()
            .is_none_or(|b| !app.bufs.borrow().contains_key(&b))
        {
            let first = app.ordered().first().copied();
            self.show_buffer(first);
        }
    }

    pub fn drop_page(&self, b: u64) {
        if let Some(p) = self.pages.borrow_mut().remove(&b) {
            self.stack.remove(&p.stack);
        }
        if self.buffer.get() == Some(b) {
            self.buffer.set(None);
        }
    }

    pub fn network_changed(&self, network: u64) {
        let Some(app) = self.app() else { return };
        if let Some(s) = app.server_of(network) {
            self.sidebar.update(&app, s);
        }
        self.update_title();
    }

    pub fn buffer_changed(&self, b: u64) {
        let Some(app) = self.app() else { return };
        self.sidebar.update(&app, b);
        if self.buffer.get() == Some(b) {
            self.update_title();
        }
    }

    pub fn buffer_cleared(&self, b: u64) {
        if let Some(p) = self.pages.borrow().get(&b) {
            p.text.clear();
            if let Some(c) = &p.comic {
                c.cleared();
            }
        }
    }

    pub fn line_added(&self, b: u64, line: &Line) {
        let text = self.pages.borrow().get(&b).map(|p| p.text.clone());
        if let Some(t) = text {
            t.add_line(line);
        }
    }

    /// Lines came in between others: the buffer's views made again.
    pub fn buffer_rewritten(&self, b: u64) {
        let page = self
            .pages
            .borrow()
            .get(&b)
            .map(|p| (p.text.clone(), p.comic.clone()));
        if let Some((text, comic)) = page {
            text.reload_in_place();
            if let Some(c) = comic {
                c.restyle_in_place();
            }
        }
    }

    pub fn line_changed(&self, b: u64, line: &Line) {
        let text = self.pages.borrow().get(&b).map(|p| p.text.clone());
        if let Some(t) = text {
            t.change_line(line);
        }
    }

    pub fn panel_changed(&self, b: u64, new: bool) {
        let comic = self.pages.borrow().get(&b).and_then(|p| p.comic.clone());
        if let Some(c) = comic {
            c.panel_changed(new);
        }
    }

    pub fn members_changed(&self, b: u64) {
        if self.buffer.get() == Some(b)
            && let Some(app) = self.app()
        {
            self.members.refresh_soon(&app, b);
            self.update_title();
        }
    }

    pub fn members_refresh(&self) {
        if let (Some(app), Some(b)) = (self.app(), self.buffer.get())
            && app.kind_of(b) == Some(BufferKind::Channel)
        {
            self.members.refresh_soon(&app, b);
        }
    }

    pub fn user_host(&self, network: u64, nick: &str, host: &str) {
        if let Some(app) = self.app() {
            dialogs::user_host(&app, network, nick, host);
        }
    }

    pub fn bans_came(&self, b: u64) {
        dialogs::bans_came(b);
    }

    pub fn my_look_changed(&self) {
        if let Some(app) = self.app() {
            self.me_portrait.set_look(&app.cast.self_look());
        }
        self.members_refresh();
    }

    pub fn restyle(&self) {
        for p in self.pages.borrow().values() {
            p.text.restyle();
            if let Some(c) = &p.comic {
                c.restyle();
            }
        }
        self.members_refresh();
        self.me_portrait.redraw();
    }

    pub fn restyle_buffer(&self, b: u64) {
        if let Some(c) = self.pages.borrow().get(&b).and_then(|p| p.comic.clone()) {
            c.restyle();
        }
    }
}

// ---------------------------------------------------------------- the sidebar

struct Sidebar {
    widget: gtk::ScrolledWindow,
    list: gtk::ListBox,
    rows: RefCell<HashMap<u64, gtk::ListBoxRow>>,
    selecting: Cell<bool>,
}

impl Sidebar {
    fn new() -> Sidebar {
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::Single)
            .build();
        list.add_css_class("navigation-sidebar");
        let widget = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&list)
            .build();
        Sidebar {
            widget,
            list,
            rows: RefCell::new(HashMap::new()),
            selecting: Cell::new(false),
        }
    }

    /// The heading over a group of Matrix rooms: a space, the loose rooms or the people.
    fn heading(group: &str) -> gtk::ListBoxRow {
        let text = match group {
            "invites" => tr("Invitations"),
            "rooms" => tr("Rooms"),
            "people" => tr("Conversations"),
            space => space.to_string(),
        };
        let label = gtk::Label::builder()
            .label(&text)
            .xalign(0.0)
            .ellipsize(pango::EllipsizeMode::End)
            .margin_start(12)
            .margin_top(8)
            .build();
        label.add_css_class("caption-heading");
        label.add_css_class("dim-label");
        gtk::ListBoxRow::builder()
            .child(&label)
            .selectable(false)
            .activatable(false)
            .build()
    }

    fn buffer_of(row: &gtk::ListBoxRow) -> Option<u64> {
        row.widget_name()
            .strip_prefix("b:")
            .and_then(|b| b.parse().ok())
    }

    fn collapsed(app: &App, network: u64) -> bool {
        let name = app.net_name(network).to_lowercase();
        app.settings
            .get("collapsed_networks")
            .as_array()
            .is_some_and(|a| a.iter().any(|n| n.as_str() == Some(&name)))
    }

    fn toggle_collapsed(app: &Rc<App>, network: u64) {
        let name = app.net_name(network).to_lowercase();
        let was = Self::collapsed(app, network);
        let mut c: Vec<Value> = app
            .settings
            .get("collapsed_networks")
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|n| n.as_str() != Some(&name))
            .collect();
        if !was {
            c.push(name.into());
        }
        app.settings.set("collapsed_networks", Value::Array(c));
        if let Some(w) = app.window() {
            w.sidebar.rebuild(app, w.buffer.get());
        }
    }

    fn row(app: &Rc<App>, b: u64) -> gtk::ListBoxRow {
        let kind = app.kind_of(b).unwrap_or(BufferKind::Query);
        let bx = gtk::Box::builder()
            .spacing(8)
            .margin_top(6)
            .margin_bottom(6)
            .margin_start(6)
            .margin_end(6)
            .build();
        if kind == BufferKind::Server {
            let ex = gtk::Button::builder().valign(gtk::Align::Center).build();
            ex.add_css_class("flat");
            ex.add_css_class("balloon-row-button");
            ex.set_widget_name("expander");
            let a = Rc::downgrade(app);
            ex.connect_clicked(move |_| {
                if let Some(app) = a.upgrade()
                    && let Some(n) = app.network_of(b)
                {
                    Self::toggle_collapsed(&app, n);
                }
            });
            bx.append(&ex);
        }
        let icon = match kind {
            BufferKind::Server => "network-server-symbolic",
            BufferKind::Channel => "balloon-channel-symbolic",
            BufferKind::Query => "avatar-default-symbolic",
        };
        bx.append(&gtk::Image::from_icon_name(icon));
        let label = gtk::Label::builder()
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(pango::EllipsizeMode::End)
            .build();
        label.set_widget_name("label");
        bx.append(&label);
        let mute = gtk::Image::from_icon_name("notifications-disabled-symbolic");
        mute.add_css_class("dim-label");
        mute.set_tooltip_text(Some(&tr("Muted")));
        mute.set_widget_name("mute");
        bx.append(&mute);
        let badge = gtk::Label::new(None);
        badge.add_css_class("balloon-badge");
        badge.set_widget_name("badge");
        bx.append(&badge);
        if kind != BufferKind::Server {
            let close = gtk::Button::builder()
                .icon_name("window-close-symbolic")
                .valign(gtk::Align::Center)
                .tooltip_text(if kind == BufferKind::Channel {
                    tr("Leave and close")
                } else {
                    tr("Close")
                })
                .build();
            for c in ["flat", "circular", "balloon-row-button", "balloon-close"] {
                close.add_css_class(c);
            }
            let a = Rc::downgrade(app);
            close.connect_clicked(move |_| {
                if let Some(app) = a.upgrade() {
                    app.close_buffer(b);
                }
            });
            bx.append(&close);
            bx.set_margin_start(30);
        }
        let row = gtk::ListBoxRow::new();
        row.set_widget_name(&format!("b:{b}"));
        row.set_child(Some(&bx));
        if kind == BufferKind::Server {
            row.add_css_class("balloon-network-row");
        }
        row
    }

    /// A row's part by name.
    fn part<T: IsA<gtk::Widget>>(row: &gtk::ListBoxRow, name: &str) -> Option<T> {
        let mut c = row.child()?.first_child();
        while let Some(w) = c {
            if w.widget_name() == name {
                return w.downcast().ok();
            }
            c = w.next_sibling();
        }
        None
    }

    fn update(&self, app: &Rc<App>, b: u64) {
        let Some(network) = app.network_of(b) else {
            return;
        };
        let Some(row) = self.rows.borrow().get(&b).cloned() else {
            // a channel of a collapsed network: its counts show on the network
            if let Some(s) = app.server_of(network)
                && s != b
                && self.rows.borrow().contains_key(&s)
            {
                self.update(app, s);
            }
            return;
        };
        let (Some(label), Some(mute), Some(badge)) = (
            Self::part::<gtk::Label>(&row, "label"),
            Self::part::<gtk::Image>(&row, "mute"),
            Self::part::<gtk::Label>(&row, "badge"),
        ) else {
            return;
        };
        let (kind, joined, mut unread, mut highlights) = {
            let bufs = app.bufs.borrow();
            let Some(buf) = bufs.get(&b) else { return };
            (buf.info.kind, buf.info.joined, buf.unread, buf.highlights)
        };
        label.set_text(&app.label(b));
        let dim = match kind {
            BufferKind::Channel => !joined,
            BufferKind::Server => !app.is_connected(network),
            BufferKind::Query => false,
        };
        label.set_opacity(if dim { 0.55 } else { 1.0 });
        let muted = app.is_muted(b);
        mute.set_visible(muted);
        if muted {
            unread = 0;
        }
        if kind == BufferKind::Server {
            label.add_css_class("heading");
            row.set_tooltip_text(app.nets.borrow().get(&network).map(|n| n.status.as_str()));
            let collapsed = Self::collapsed(app, network);
            if let Some(ex) = Self::part::<gtk::Button>(&row, "expander") {
                ex.set_icon_name(if collapsed {
                    "pan-end-symbolic"
                } else {
                    "pan-down-symbolic"
                });
                ex.set_tooltip_text(Some(&if collapsed {
                    tr("Expand")
                } else {
                    tr("Collapse")
                }));
            }
            if collapsed {
                // the hidden channels' counts show on the network
                let others: Vec<(u64, u32, u32)> = app
                    .bufs
                    .borrow()
                    .values()
                    .filter(|x| x.info.network == network && x.info.id != b)
                    .map(|x| (x.info.id, x.unread, x.highlights))
                    .collect();
                for (id, u, h) in others {
                    if !app.is_muted(id) {
                        unread += u;
                    }
                    highlights += h;
                }
            }
        }
        let n = if highlights > 0 { highlights } else { unread };
        badge.set_visible(n > 0);
        badge.set_text(&if n < 1000 {
            n.to_string()
        } else {
            "999+".into()
        });
        if highlights > 0 {
            badge.add_css_class("highlight");
        } else {
            badge.remove_css_class("highlight");
        }
        if unread > 0 && highlights == 0 {
            label.add_css_class("balloon-unread");
        } else {
            label.remove_css_class("balloon-unread");
        }
    }

    fn rebuild(&self, app: &Rc<App>, current: Option<u64>) {
        self.selecting.set(true);
        self.list.remove_all();
        self.rows.borrow_mut().clear();
        let mut group = String::new();
        for b in app.ordered() {
            let Some(network) = app.network_of(b) else {
                continue;
            };
            let server = app.server_of(network) == Some(b);
            if server {
                group.clear();
            }
            if !server && Some(b) != current && Self::collapsed(app, network) {
                continue;
            }
            // Matrix rooms come in groups: a heading for each
            let g = app
                .bufs
                .borrow()
                .get(&b)
                .map(|x| x.info.group.clone())
                .unwrap_or_default();
            if !server && !g.is_empty() && g != group {
                self.list.append(&Self::heading(&g));
                group = g;
            }
            let r = Self::row(app, b);
            self.list.append(&r);
            self.rows.borrow_mut().insert(b, r);
            self.update(app, b);
        }
        if let Some(r) = current.and_then(|c| self.rows.borrow().get(&c).cloned()) {
            self.list.select_row(Some(&r));
        }
        self.selecting.set(false);
    }

    fn select(&self, app: &Rc<App>, b: Option<u64>) {
        if let Some(b) = b
            && !self.rows.borrow().contains_key(&b)
        {
            // a channel of a collapsed network
            self.rebuild(app, Some(b));
        }
        let r = b.and_then(|b| self.rows.borrow().get(&b).cloned());
        if self.list.selected_row() != r {
            self.selecting.set(true);
            self.list.select_row(r.as_ref());
            self.selecting.set(false);
        }
    }
}

// ---------------------------------------------------------------- the people

struct Members {
    widget: gtk::Box,
    list: gtk::ListBox,
    count: gtk::Label,
    search: gtk::SearchEntry,
    pending: Rc<Cell<Option<glib::SourceId>>>,
}

impl Members {
    fn new() -> Members {
        let widget = gtk::Box::new(gtk::Orientation::Vertical, 0);
        widget.add_css_class("balloon-members");
        let search = gtk::SearchEntry::builder()
            .placeholder_text(tr("Filter"))
            .margin_start(8)
            .margin_end(8)
            .margin_top(8)
            .margin_bottom(4)
            .build();
        widget.append(&search);
        let count = gtk::Label::builder()
            .xalign(0.0)
            .margin_start(12)
            .margin_bottom(4)
            .build();
        count.add_css_class("dim-label");
        count.add_css_class("caption");
        widget.append(&count);
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .build();
        list.add_css_class("navigation-sidebar");
        let s = search.clone();
        list.set_filter_func(move |row| {
            let q = s.text().to_lowercase();
            q.is_empty() || Self::nick_of(row).to_lowercase().contains(&q)
        });
        let l = list.clone();
        search.connect_search_changed(move |_| l.invalidate_filter());
        let sw = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&list)
            .build();
        widget.append(&sw);
        Members {
            widget,
            list,
            count,
            search,
            pending: Rc::new(Cell::new(None)),
        }
    }

    fn nick_of(row: &gtk::ListBoxRow) -> String {
        row.widget_name().trim_start_matches("m:").to_string()
    }

    fn refresh_soon(&self, app: &Rc<App>, b: u64) {
        if let Some(id) = self.pending.take() {
            id.remove();
        }
        let a = Rc::downgrade(app);
        let pending = self.pending.clone();
        let id = glib::timeout_add_local_once(std::time::Duration::from_millis(150), move || {
            pending.set(None);
            if let Some(app) = a.upgrade()
                && let Some(w) = app.window()
                && w.current() == Some(b)
            {
                w.members.fill(&app, b);
            }
        });
        self.pending.set(Some(id));
    }

    fn show(&self, app: &Rc<App>, b: Option<u64>) {
        self.search.set_text("");
        match b {
            Some(b) => self.fill(app, b),
            None => {
                self.list.remove_all();
                self.count.set_text("");
            }
        }
    }

    fn fill(&self, app: &Rc<App>, b: u64) {
        self.list.remove_all();
        let Some(network) = app.network_of(b) else {
            return;
        };
        let isup = app.isupport(network);
        let mut members = app.session.members(b);
        members.sort_by_cached_key(|m| {
            (
                isup.as_ref().map_or(99, |i| i.rank(m.prefix.clone())),
                m.nick.to_lowercase(),
            )
        });
        self.count.set_text(&if members.len() == 1 {
            tr("1 person")
        } else {
            trf("{n} people", &[("n", &members.len().to_string())])
        });
        let th = text_theme(&app.settings.str("text_theme"));
        let dark = th
            .dark_bg()
            .unwrap_or_else(|| adw::StyleManager::default().is_dark());
        let chars = isup.as_ref().map_or("@+".into(), |i| i.prefix_chars());
        for m in members.iter().take(3000) {
            let row = gtk::ListBoxRow::new();
            row.set_widget_name(&format!("m:{}", m.nick));
            let bx = gtk::Box::builder()
                .spacing(2)
                .margin_start(4)
                .margin_end(4)
                .margin_top(3)
                .margin_bottom(3)
                .build();
            let top = m
                .prefix
                .chars()
                .min_by_key(|c| chars.find(*c).unwrap_or(99))
                .map(String::from)
                .unwrap_or_default();
            let pre = gtk::Label::builder()
                .label(if top.is_empty() { " " } else { &top })
                .width_chars(1)
                .xalign(1.0)
                .build();
            pre.add_css_class("balloon-prefix");
            let tip = match top.as_str() {
                "~" => Some("founder"),
                "&" => Some("admin"),
                "@" => Some("operator"),
                "%" => Some("half-operator"),
                "+" => Some("voice"),
                _ => None,
            };
            if let Some(t) = tip {
                pre.set_tooltip_text(Some(&tr(t)));
            }
            let lab = gtk::Label::builder()
                .label(&m.nick)
                .xalign(0.0)
                .hexpand(true)
                .ellipsize(pango::EllipsizeMode::End)
                .build();
            if app.settings.bool("nick_colors") && !app.is_self(network, &m.nick) {
                let c = th.nick_color(&m.nick, dark);
                lab.set_markup(&format!("<span foreground=\"{c}\">{}</span>", esc(&m.nick)));
                pre.set_markup(&format!(
                    "<span foreground=\"{c}\">{}</span>",
                    esc(&pre.text())
                ));
            }
            if m.away {
                lab.set_opacity(0.5);
                pre.set_opacity(0.5);
            }
            bx.append(&pre);
            bx.append(&lab);
            row.set_child(Some(&bx));
            let mut tip = m.nick.clone();
            if let Some(h) = &m.host {
                tip.push_str(&format!("\n{h}"));
            }
            if let Some(a) = &m.account {
                tip.push_str(&format!("\n{}: {a}", tr("account")));
            }
            if m.away {
                tip.push_str(&format!("\n{}", tr("away")));
            }
            tip.push_str(&format!(
                "\n{} {}",
                tr("drawn as"),
                capitalize(&app.cast.look_for(m.nick.clone()))
            ));
            row.set_tooltip_text(Some(&tip));
            self.list.append(&row);
        }
    }
}

// ---------------------------------------------------------------- keyboard shortcuts

fn translate_ui(xml: &str) -> String {
    let re = regex::Regex::new(r#"(<property name="title"[^>]*>)([^<]+)(</property>)"#).unwrap();
    re.replace_all(xml, |c: &regex::Captures| {
        format!("{}{}{}", &c[1], esc(&tr(&c[2])), &c[3])
    })
    .into_owned()
}

const SHORTCUTS_UI: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<interface>
  <object class="GtkShortcutsWindow" id="help_overlay">
    <property name="modal">True</property>
    <child>
      <object class="GtkShortcutsSection">
        <property name="section-name">shortcuts</property>
        <child>
          <object class="GtkShortcutsGroup">
            <property name="title" translatable="yes">General</property>
            <child><object class="GtkShortcutsShortcut"><property name="accelerator">&lt;Control&gt;e</property><property name="title">Comic / text view</property></object></child>
            <child><object class="GtkShortcutsShortcut"><property name="accelerator">&lt;Control&gt;p</property><property name="title">Show or hide people</property></object></child>
            <child><object class="GtkShortcutsShortcut"><property name="accelerator">F9</property><property name="title">Show or hide networks and channels</property></object></child>
            <child><object class="GtkShortcutsShortcut"><property name="accelerator">&lt;Control&gt;&lt;Shift&gt;m</property><property name="title">Mentions</property></object></child>
            <child><object class="GtkShortcutsShortcut"><property name="accelerator">&lt;Control&gt;f</property><property name="title">Search in this window</property></object></child>
            <child><object class="GtkShortcutsShortcut"><property name="accelerator">&lt;Control&gt;plus &lt;Control&gt;minus</property><property name="title">Bigger / smaller (letters or comic panels)</property></object></child>
            <child><object class="GtkShortcutsShortcut"><property name="accelerator">&lt;Control&gt;0</property><property name="title">Normal size</property></object></child>
            <child><object class="GtkShortcutsShortcut"><property name="accelerator">&lt;Control&gt;comma</property><property name="title">Preferences</property></object></child>
            <child><object class="GtkShortcutsShortcut"><property name="accelerator">&lt;Control&gt;q</property><property name="title">Quit</property></object></child>
          </object>
        </child>
        <child>
          <object class="GtkShortcutsGroup">
            <property name="title" translatable="yes">Channels</property>
            <child><object class="GtkShortcutsShortcut"><property name="accelerator">&lt;Control&gt;Page_Down &lt;Alt&gt;Down</property><property name="title">Next channel</property></object></child>
            <child><object class="GtkShortcutsShortcut"><property name="accelerator">&lt;Control&gt;Page_Up &lt;Alt&gt;Up</property><property name="title">Previous channel</property></object></child>
            <child><object class="GtkShortcutsShortcut"><property name="accelerator">&lt;Alt&gt;1...9</property><property name="title">Go to channel 1 to 9</property></object></child>
            <child><object class="GtkShortcutsShortcut"><property name="accelerator">&lt;Control&gt;j &lt;Alt&gt;a</property><property name="title">Next unread channel</property></object></child>
            <child><object class="GtkShortcutsShortcut"><property name="accelerator">&lt;Control&gt;w</property><property name="title">Leave / close channel</property></object></child>
          </object>
        </child>
        <child>
          <object class="GtkShortcutsGroup">
            <property name="title" translatable="yes">Typing</property>
            <child><object class="GtkShortcutsShortcut"><property name="accelerator">Tab</property><property name="title">Complete nickname, channel or command</property></object></child>
            <child><object class="GtkShortcutsShortcut"><property name="accelerator">Up Down</property><property name="title">Earlier lines</property></object></child>
            <child><object class="GtkShortcutsShortcut"><property name="accelerator">Page_Up Page_Down</property><property name="title">Scroll</property></object></child>
            <child><object class="GtkShortcutsShortcut"><property name="accelerator">&lt;Control&gt;l</property><property name="title">Go to the input line</property></object></child>
          </object>
        </child>
      </object>
    </child>
  </object>
</interface>
"#;

// ---------------------------------------------------------------- testing

/// For testing (SLOPPY_BALLOON_SNAPSHOT=file.png, SLOPPY_BALLOON_SHOW=#channel,
/// SLOPPY_BALLOON_VIEW=comic|text, SLOPPY_BALLOON_SAY=lines|to type, SLOPPY_BALLOON_THREAD=1
/// to open a thread): after a few seconds
/// show the channel, type, save a picture of the window and quit.
pub fn test_hook(app: &Rc<App>) {
    let Ok(path) = std::env::var("SLOPPY_BALLOON_SNAPSHOT") else {
        return;
    };
    let show = std::env::var("SLOPPY_BALLOON_SHOW").unwrap_or_default();
    let say = std::env::var("SLOPPY_BALLOON_SAY").unwrap_or_default();
    let view = std::env::var("SLOPPY_BALLOON_VIEW").unwrap_or_default();
    let wait: u32 = std::env::var("SLOPPY_BALLOON_WAIT")
        .ok()
        .and_then(|w| w.parse().ok())
        .unwrap_or(6);
    let a = Rc::downgrade(app);
    glib::timeout_add_seconds_local_once(wait, move || {
        let Some(app) = a.upgrade() else { return };
        let Some(w) = app.window() else { return };
        let found = app
            .bufs
            .borrow()
            .values()
            .find(|b| b.info.name == show || (!b.info.title.is_empty() && b.info.title == show))
            .map(|b| b.info.id);
        if found.is_some() {
            w.show_buffer(found);
        }
        if !view.is_empty() {
            if view == "comic" {
                &w.view_comic
            } else {
                &w.view_text
            }
            .set_active(true);
        }
        if let (Some(b), false) = (found, say.is_empty()) {
            for line in say.split('|') {
                app.send_input(b, line);
            }
        }
        // SLOPPY_BALLOON_THREAD=1: open the first thread in the buffer shown (Matrix)
        if let (Some(b), Ok(_)) = (found, std::env::var("SLOPPY_BALLOON_THREAD"))
            && let Some(l) = app
                .lines(b, 1000)
                .into_iter()
                .find(|l| l.thread_replies > 0 && !l.msgid.is_empty())
        {
            app.open_thread(b, &l.msgid);
        }
        if let Ok(f) = std::env::var("SLOPPY_BALLOON_UPLOAD") {
            dialogs::test_upload(&w, &f);
        }
        // SLOPPY_BALLOON_MESSAGE=menu|reply:text|edit:text|react:key|delete|menu-theirs|
        // report:why|ask-report|ignore[:off]|open (its file): act on the last
        // message in the buffer shown (edit, delete: the last one of ours)
        // SLOPPY_BALLOON_CREATE=name: make a private, encrypted room (Matrix)
        if let (Some(b), Ok(name)) = (found, std::env::var("SLOPPY_BALLOON_CREATE"))
            && let Some(id) = app.network_of(b).and_then(|n| app.config_id_of(n))
            && let Some(crate::app::Backend::Matrix(a)) = app.backends.borrow().get(&id)
        {
            a.create_room(name, "Made by a test".into(), false, true);
        }
        // SLOPPY_BALLOON_SAVE_COMIC=path: the comic in view as a picture
        if let (Some(b), Ok(path)) = (found, std::env::var("SLOPPY_BALLOON_SAVE_COMIC")) {
            let pic = w.comic_picture(b);
            eprintln!("save-comic: {:?}", pic.map(|p| p.save_to_png(&path)));
        }
        // SLOPPY_BALLOON_FIND=text: search the window shown
        if let (Some(_), Ok(q)) = (found, std::env::var("SLOPPY_BALLOON_FIND")) {
            w.search_bar.set_search_mode(true);
            w.search.set_text(&q);
            w.do_search();
        }
        // SLOPPY_BALLOON_SCROLL=top: the user scrolls to the top, a few times
        if let (Some(b), Ok(_)) = (found, std::env::var("SLOPPY_BALLOON_SCROLL")) {
            let ww = Rc::downgrade(&w);
            let n = Cell::new(0);
            glib::timeout_add_local(std::time::Duration::from_secs(2), move || {
                let Some(w) = ww.upgrade() else {
                    return glib::ControlFlow::Break;
                };
                if let Some(p) = w.pages.borrow().get(&b) {
                    let adj = p.text.widget.vadjustment();
                    adj.set_value(1.0);
                    adj.set_value(0.0);
                }
                n.set(n.get() + 1);
                if n.get() < 4 {
                    glib::ControlFlow::Continue
                } else {
                    glib::ControlFlow::Break
                }
            });
        }
        // SLOPPY_BALLOON_INVITE=accept|decline: the invitation shown (Matrix)
        if let (Some(b), Ok(m)) = (found, std::env::var("SLOPPY_BALLOON_INVITE")) {
            if m == "accept" {
                app.accept_invite(b);
            } else {
                app.close_buffer(b);
            }
        }
        if let (Some(b), Ok(m)) = (found, std::env::var("SLOPPY_BALLOON_MESSAGE")) {
            let (what, arg) = m.split_once(':').unwrap_or((&m, ""));
            let mine = matches!(what, "edit" | "delete");
            let theirs = matches!(
                what,
                "menu-theirs" | "report" | "ask-report" | "ignore" | "open"
            );
            if let Some(l) = app.lines(b, 1000).into_iter().rev().find(|l| {
                !l.msgid.is_empty() && !l.deleted && (l.own || !mine) && !(theirs && l.own)
            }) {
                match what {
                    "menu" | "menu-theirs" => {
                        let page = w.stack.visible_child().unwrap_or(w.stack.clone().upcast());
                        let (x, y) = (page.width() as f64 / 2.0, page.height() as f64 - 40.0);
                        crate::message::menu(&w, &page, x, y, b, l);
                    }
                    "reply" => {
                        w.start_reply(b, &l);
                        w.entry.set_text(arg);
                        w.on_enter();
                    }
                    "edit" => {
                        w.start_edit(b, &l);
                        w.entry.set_text(arg);
                        w.on_enter();
                    }
                    "react" => app.react(b, &l.msgid, arg),
                    "delete" => app.delete(b, &l.msgid),
                    "report" => app.report(b, &l.msgid, arg),
                    "ask-report" => crate::message::ask_report(&w, b, &l),
                    "ignore" => app.ignore(b, &l.nick, arg != "off"),
                    "open" => app.fetch_media(b, &l.msgid, false),
                    _ => {}
                }
            }
        }
        // SLOPPY_BALLOON_OFFER=file: the dialog that asks before uploading (nothing is sent)
        if let Ok(f) = std::env::var("SLOPPY_BALLOON_OFFER")
            && let Ok(data) = std::fs::read(&f)
        {
            dialogs::offer_upload(&w, &f, "image/jpeg", data, None);
        }
        // actions to run, e.g. app.preferences or win.bans
        if let Ok(acts) = std::env::var("SLOPPY_BALLOON_ACTION") {
            for a in acts.split(',').filter(|a| !a.is_empty()) {
                let _ = WidgetExt::activate_action(&w.win, a, None);
            }
        }
        let a = Rc::downgrade(&app);
        let tries = Cell::new(0);
        glib::timeout_add_seconds_local(3, move || {
            let Some(app) = a.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let Some(w) = app.window() else {
                return glib::ControlFlow::Break;
            };
            let paintable = gtk::WidgetPaintable::new(Some(&w.win));
            let (width, height) = (w.win.width(), w.win.height());
            let snap = gtk::Snapshot::new();
            paintable.snapshot(&snap, width as f64, height as f64);
            if let Some(node) = snap.to_node()
                && let Some(r) = w.win.native().and_then(|n| n.renderer())
            {
                let tex = r.render_texture(
                    &node,
                    Some(&graphene::Rect::new(0.0, 0.0, width as f32, height as f32)),
                );
                if let Err(e) = tex.save_to_png(&path) {
                    eprintln!("snapshot: {e}");
                }
                // an open message menu: a picture of its own
                if let Some(pop) = crate::message::open_menu() {
                    let pp = gtk::WidgetPaintable::new(Some(&pop));
                    let (pw, ph) = (pop.width().max(1), pop.height().max(1));
                    let snap = gtk::Snapshot::new();
                    pp.snapshot(&snap, pw as f64, ph as f64);
                    if let Some(node) = snap.to_node()
                        && let Some(r) = pop.native().and_then(|n| n.renderer())
                    {
                        let t = r.render_texture(
                            &node,
                            Some(&graphene::Rect::new(0.0, 0.0, pw as f32, ph as f32)),
                        );
                        let _ = t.save_to_png(path.replace(".png", "-menu.png"));
                    }
                }
            } else {
                // the window may not have been drawn yet: once more, a little later
                tries.set(tries.get() + 1);
                if tries.get() < 5 {
                    w.win.queue_draw();
                    return glib::ControlFlow::Continue;
                }
                eprintln!(
                    "snapshot: nothing to save ({width}x{height}, mapped: {})",
                    w.win.is_mapped()
                );
            }
            for (id, b) in app.bufs.borrow().iter() {
                let panels = app
                    .comics
                    .borrow()
                    .get(id)
                    .map_or(0, |c| c.panels.borrow().len());
                eprintln!(
                    "buffer {:?} {:?}: {} lines, {} people, {} panels",
                    b.info.kind,
                    b.info.name,
                    app.lines(*id, 10000).len(),
                    app.session.members(*id).len(),
                    panels
                );
            }
            eprintln!("mentions: {}", app.mentions.borrow().len());
            app.gtk.quit();
            glib::ControlFlow::Break
        });
    });
}
