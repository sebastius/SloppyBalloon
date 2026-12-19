//! The window: networks and channels on the left, the buffer in the middle, the people in
//! it on the right, and the line to type in at the bottom.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use adw::prelude::*;
use balloon_core::model::{BufferKind, Line};
use gtk::{gio, glib, pango};
use serde_json::Value;

use crate::app::App;
use crate::i18n::{tr, trf};
use crate::textview::TextPage;
use crate::theme::text_theme;

pub struct Window {
    app: Weak<App>,
    pub win: adw::ApplicationWindow,
    pub sidebar: Sidebar,
    title: adw::WindowTitle,
    banner: adw::Banner,
    topic: gtk::Label,
    topic_rev: gtk::Revealer,
    stack: gtk::Stack,
    entry: gtk::Entry,
    nick_btn: gtk::Button,
    members: Members,
    toasts: adw::ToastOverlay,
    pages: RefCell<HashMap<u64, Rc<TextPage>>>,
    buffer: Cell<Option<u64>>,
    /// typed lines, for the arrow keys: newest last
    history: RefCell<Vec<String>>,
    history_at: Cell<usize>,
}

impl Window {
    pub fn new(app: &Rc<App>) -> Rc<Window> {
        let s = &app.settings;
        let geo = s.get("window");
        let num = |k: &str, d: i64| geo.get(k).and_then(Value::as_i64).unwrap_or(d) as i32;
        let win = adw::ApplicationWindow::builder()
            .application(&app.gtk)
            .title("Sloppy Balloon")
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
        let menu = gio::Menu::new();
        let sec = gio::Menu::new();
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

        // ---- content
        let title = adw::WindowTitle::new("Sloppy Balloon", "");
        let hb = adw::HeaderBar::builder().title_widget(&title).build();
        let channels_btn = gtk::ToggleButton::builder()
            .icon_name("sidebar-show-symbolic")
            .active(s.get("show_channels").as_bool().unwrap_or(true))
            .tooltip_text(tr("Networks and channels (F9)"))
            .build();
        hb.pack_start(&channels_btn);
        let members_btn = gtk::ToggleButton::builder()
            .icon_name("system-users-symbolic")
            .active(s.get("show_members").as_bool().unwrap_or(true))
            .tooltip_text(tr("People (Ctrl+P)"))
            .build();
        hb.pack_end(&members_btn);

        let banner = adw::Banner::builder().button_label(tr("Connect")).build();
        let topic = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(pango::WrapMode::WordChar)
            .lines(2)
            .ellipsize(pango::EllipsizeMode::End)
            .selectable(true)
            .margin_start(12)
            .margin_end(12)
            .margin_top(6)
            .margin_bottom(6)
            .build();
        topic.add_css_class("balloon-topic");
        let topic_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
        topic_box.append(&topic);
        topic_box.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        let topic_rev = gtk::Revealer::builder()
            .child(&topic_box)
            .transition_type(gtk::RevealerTransitionType::SlideDown)
            .build();
        let stack = gtk::Stack::builder().vexpand(true).hexpand(true).build();
        let placeholder = adw::StatusPage::builder()
            .icon_name("user-available-symbolic")
            .title(tr("Welcome to Sloppy Balloon"))
            .description(tr(
                "IRC as a comic strip — or as plain text, whichever you like. Add an IRC network or your The Lounge account to start.",
            ))
            .build();
        stack.add_named(&placeholder, Some("empty"));

        let nick_btn = gtk::Button::builder()
            .valign(gtk::Align::Center)
            .tooltip_text(tr("Change nickname"))
            .build();
        nick_btn.add_css_class("flat");
        let entry = gtk::Entry::builder().hexpand(true).build();
        let send = gtk::Button::builder()
            .icon_name("mail-send-symbolic")
            .tooltip_text(tr("Send"))
            .valign(gtk::Align::Center)
            .build();
        send.add_css_class("circular");
        let ibox = gtk::Box::builder()
            .spacing(6)
            .margin_start(8)
            .margin_end(8)
            .margin_top(6)
            .margin_bottom(6)
            .build();
        ibox.append(&nick_btn);
        ibox.append(&entry);
        ibox.append(&send);

        let members = Members::new();
        let split = adw::OverlaySplitView::builder()
            .sidebar_position(gtk::PackType::End)
            .content(&stack)
            .sidebar(&members.widget)
            .min_sidebar_width(180.0)
            .max_sidebar_width(260.0)
            .show_sidebar(s.get("show_members").as_bool().unwrap_or(true))
            .build();
        members_btn
            .bind_property("active", &split, "show-sidebar")
            .bidirectional()
            .sync_create()
            .build();

        let main = gtk::Box::new(gtk::Orientation::Vertical, 0);
        main.append(&banner);
        main.append(&topic_rev);
        main.append(&split);
        let tv = adw::ToolbarView::new();
        tv.add_top_bar(&hb);
        tv.set_content(Some(&main));
        tv.add_bottom_bar(&ibox);
        tv.set_bottom_bar_style(adw::ToolbarStyle::Raised);
        let nav = adw::OverlaySplitView::builder()
            .content(&tv)
            .sidebar(&side_tv)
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

        let w = Rc::new(Window {
            app: Rc::downgrade(app),
            win,
            sidebar,
            title,
            banner,
            topic,
            topic_rev,
            stack,
            entry,
            nick_btn,
            members,
            toasts,
            pages: RefCell::new(HashMap::new()),
            buffer: Cell::new(None),
            history: RefCell::new(Vec::new()),
            history_at: Cell::new(0),
        });

        // ---- what the parts do
        let me = Rc::downgrade(&w);
        w.sidebar.list.connect_row_selected(move |_, row| {
            let (Some(me), Some(row)) = (me.upgrade(), row) else {
                return;
            };
            if me.sidebar.selecting.get() {
                return;
            }
            let id = me
                .sidebar
                .rows
                .borrow()
                .iter()
                .find(|(_, r)| *r == row)
                .map(|(b, _)| *b);
            if id.is_some() {
                me.show_buffer(id);
            }
        });
        let me = Rc::downgrade(&w);
        w.entry.connect_activate(move |e| {
            if let Some(me) = me.upgrade() {
                me.on_enter(e);
            }
        });
        let e = w.entry.clone();
        send.connect_clicked(move |_| e.emit_activate());
        let keys = gtk::EventControllerKey::new();
        let me = Rc::downgrade(&w);
        keys.connect_key_pressed(move |_, key, _code, _state| {
            let Some(me) = me.upgrade() else {
                return glib::Propagation::Proceed;
            };
            match key {
                gtk::gdk::Key::Up => me.recall(-1),
                gtk::gdk::Key::Down => me.recall(1),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        w.entry.add_controller(keys);
        let me = Rc::downgrade(&w);
        w.banner.connect_button_clicked(move |_| {
            if let Some(me) = me.upgrade()
                && let (Some(app), Some(b)) = (me.app.upgrade(), me.buffer.get())
            {
                app.connect_buffer(b);
            }
        });
        let me = Rc::downgrade(&w);
        w.nick_btn.connect_clicked(move |_| {
            if let Some(me) = me.upgrade() {
                me.ask_nick();
            }
        });
        let me = Rc::downgrade(&w);
        w.members.list.connect_row_activated(move |_, row| {
            if let (Some(me), Some(nick)) = (
                me.upgrade(),
                row.widget_name().strip_prefix("m:").map(String::from),
            ) && let (Some(app), Some(b)) = (me.app.upgrade(), me.buffer.get())
            {
                app.send_input(b, &format!("/query {nick}"));
            }
        });
        let a = Rc::downgrade(app);
        let (nav2, split2) = (nav.clone(), split.clone());
        w.win.connect_close_request(move |win| {
            if let Some(app) = a.upgrade() {
                let max = win.is_maximized();
                let (width, height) = win.default_size();
                app.settings.set(
                    "window",
                    serde_json::json!({"width": width, "height": height, "maximized": max}),
                );
                app.settings
                    .set("show_channels", nav2.shows_sidebar().into());
                app.settings
                    .set("show_members", split2.shows_sidebar().into());
            }
            glib::Propagation::Proceed
        });
        let a = Rc::downgrade(app);
        adw::StyleManager::default().connect_dark_notify(move |_| {
            if let Some(app) = a.upgrade() {
                app.update_css();
                if let Some(w) = app.window() {
                    w.restyle();
                }
            }
        });
        w
    }

    pub fn present(&self) {
        self.win.present();
    }

    pub fn current(&self) -> Option<u64> {
        self.buffer.get()
    }

    pub fn toast(&self, text: &str) {
        self.toasts.add_toast(
            adw::Toast::builder()
                .title(glib::markup_escape_text(text))
                .timeout(4)
                .build(),
        );
    }

    fn page(&self, app: &Rc<App>, b: u64) -> Rc<TextPage> {
        if let Some(p) = self.pages.borrow().get(&b) {
            return p.clone();
        }
        let p = TextPage::new(app, b);
        self.stack.add_named(&p.widget, Some(&format!("b{b}")));
        self.pages.borrow_mut().insert(b, p.clone());
        p
    }

    pub fn show_buffer(&self, b: Option<u64>) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let b = b.filter(|b| app.bufs.borrow().contains_key(b));
        self.buffer.set(b);
        match b {
            None => self.stack.set_visible_child_name("empty"),
            Some(b) => {
                let p = self.page(&app, b);
                self.stack.set_visible_child(&p.widget);
                app.opened(b);
                self.buffer_changed(b);
                self.entry.grab_focus();
            }
        }
        self.sidebar.select(b);
        self.members.show(&app, b);
        self.update_title();
    }

    fn update_title(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let Some(b) = self.buffer.get() else {
            self.title.set_title("Sloppy Balloon");
            self.title.set_subtitle("");
            self.banner.set_revealed(false);
            self.topic_rev.set_reveal_child(false);
            self.nick_btn.set_visible(false);
            return;
        };
        let bufs = app.bufs.borrow();
        let Some(buf) = bufs.get(&b) else { return };
        let nets = app.nets.borrow();
        let net = nets.get(&buf.info.network);
        let label = buf.label(&app);
        let (net_name, status) = net
            .map(|n| (n.info.name.clone(), n.status.clone()))
            .unwrap_or_default();
        let sub = match buf.info.kind {
            BufferKind::Channel if buf.info.joined => {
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
        self.title.set_title(&label);
        self.title
            .set_subtitle(&if buf.info.kind == BufferKind::Server {
                sub
            } else {
                format!("{net_name} · {sub}")
            });
        let topic = balloon_core::format::strip(buf.info.topic.clone());
        self.topic.set_text(&topic);
        self.topic_rev.set_reveal_child(!topic.is_empty());
        let connected = net.is_some_and(|n| n.connected);
        let status = if status.is_empty() {
            tr("Disconnected")
        } else {
            status
        };
        self.banner.set_title(&trf(
            "{net}: {status}",
            &[("net", &net_name), ("status", &status)],
        ));
        self.banner.set_revealed(!connected);
        self.nick_btn.set_visible(true);
        self.nick_btn
            .set_label(&net.map(|n| n.info.nick.clone()).unwrap_or_default());
    }

    fn on_enter(&self, e: &gtk::Entry) {
        let text = e.text().to_string();
        let (Some(app), Some(b)) = (self.app.upgrade(), self.buffer.get()) else {
            return;
        };
        if text.trim().is_empty() {
            return;
        }
        e.set_text("");
        {
            let mut h = self.history.borrow_mut();
            h.push(text.clone());
            let n = h.len();
            if n > 200 {
                h.drain(..n - 200);
            }
            self.history_at.set(h.len());
        }
        // more than one line pasted: each its own message
        for line in text.split('\n').filter(|l| !l.trim().is_empty()) {
            app.send_input(b, line.trim_end_matches('\r'));
        }
    }

    fn recall(&self, d: i32) {
        let h = self.history.borrow();
        let at = (self.history_at.get() as i32 + d).clamp(0, h.len() as i32) as usize;
        self.history_at.set(at);
        self.entry.set_text(h.get(at).map_or("", String::as_str));
        self.entry.set_position(-1);
    }

    fn ask_nick(&self) {
        let (Some(app), Some(b)) = (self.app.upgrade(), self.buffer.get()) else {
            return;
        };
        let entry = gtk::Entry::builder()
            .text(self.nick_btn.label().unwrap_or_default())
            .activates_default(true)
            .build();
        let dlg = adw::AlertDialog::builder()
            .heading(tr("Change nickname"))
            .extra_child(&entry)
            .build();
        dlg.add_responses(&[("cancel", &tr("Cancel")), ("ok", &tr("Change"))]);
        dlg.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
        dlg.set_default_response(Some("ok"));
        let a = Rc::downgrade(&app);
        dlg.connect_response(None, move |_, resp| {
            let nick = entry.text().trim().to_string();
            if let Some(app) = a.upgrade()
                && resp == "ok"
                && !nick.is_empty()
            {
                app.send_input(b, &format!("/nick {nick}"));
            }
        });
        dlg.present(Some(&self.win));
    }

    // ------------------------------------------------------------ what the app tells

    pub fn buffers_changed(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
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

    pub fn network_changed(&self, network: u64) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let server = app.nets.borrow().get(&network).map(|n| n.info.server);
        if let Some(s) = server {
            self.sidebar.update(&app, s);
        }
        self.update_title();
    }

    pub fn buffer_changed(&self, b: u64) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        self.sidebar.update(&app, b);
        if self.buffer.get() == Some(b) {
            self.update_title();
        }
    }

    pub fn buffer_removed(&self, b: u64) {
        if let Some(p) = self.pages.borrow_mut().remove(&b) {
            self.stack.remove(&p.widget);
        }
        if self.buffer.get() == Some(b) {
            self.buffer.set(None);
        }
        self.buffers_changed();
    }

    pub fn buffer_cleared(&self, b: u64) {
        if let Some(p) = self.pages.borrow().get(&b) {
            p.clear();
        }
    }

    pub fn line_added(&self, b: u64, line: &Line) {
        if let Some(p) = self.pages.borrow().get(&b) {
            p.add_line(line);
        }
    }

    pub fn members_changed(&self, b: u64) {
        if self.buffer.get() == Some(b)
            && let Some(app) = self.app.upgrade()
        {
            self.members.refresh_soon(&app, b);
            self.update_title();
        }
    }

    pub fn restyle(&self) {
        for p in self.pages.borrow().values() {
            p.reload();
        }
    }
}

// ---------------------------------------------------------------- the sidebar

pub struct Sidebar {
    pub widget: gtk::ScrolledWindow,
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

    fn row(app: &Rc<App>, b: u64) -> gtk::ListBoxRow {
        let kind = app
            .bufs
            .borrow()
            .get(&b)
            .map(|b| b.info.kind)
            .unwrap_or(BufferKind::Query);
        let bx = gtk::Box::builder()
            .spacing(8)
            .margin_top(6)
            .margin_bottom(6)
            .margin_start(6)
            .margin_end(6)
            .build();
        let icon = match kind {
            BufferKind::Server => "network-server-symbolic",
            BufferKind::Channel => "user-available-symbolic",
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
        bx.append(&mute);
        let badge = gtk::Label::new(None);
        badge.add_css_class("balloon-badge");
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
        row.set_child(Some(&bx));
        if kind == BufferKind::Server {
            row.add_css_class("balloon-network-row");
        }
        row
    }

    /// The parts of a row: its label, mute icon and badge.
    fn parts(row: &gtk::ListBoxRow) -> Option<(gtk::Label, gtk::Image, gtk::Label)> {
        let bx = row.child()?.downcast::<gtk::Box>().ok()?;
        let label = bx.first_child()?.next_sibling()?;
        let mute = label.next_sibling()?;
        let badge = mute.next_sibling()?;
        Some((
            label.downcast().ok()?,
            mute.downcast().ok()?,
            badge.downcast().ok()?,
        ))
    }

    fn update(&self, app: &Rc<App>, b: u64) {
        let Some(row) = self.rows.borrow().get(&b).cloned() else {
            return;
        };
        let Some((label, mute, badge)) = Self::parts(&row) else {
            return;
        };
        let bufs = app.bufs.borrow();
        let Some(buf) = bufs.get(&b) else { return };
        label.set_text(&buf.label(app));
        let nets = app.nets.borrow();
        let net = nets.get(&buf.info.network);
        let dim = match buf.info.kind {
            BufferKind::Channel => !buf.info.joined,
            BufferKind::Server => !net.is_some_and(|n| n.connected),
            BufferKind::Query => false,
        };
        label.set_opacity(if dim { 0.55 } else { 1.0 });
        drop(nets);
        drop(bufs);
        let muted = app.is_muted(b);
        mute.set_visible(muted);
        let bufs = app.bufs.borrow();
        let buf = &bufs[&b];
        let (unread, highlights) = (if muted { 0 } else { buf.unread }, buf.highlights);
        if buf.info.kind == BufferKind::Server {
            label.add_css_class("heading");
            row.set_tooltip_text(
                app.nets
                    .borrow()
                    .get(&buf.info.network)
                    .map(|n| n.status.as_str()),
            );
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

    pub fn rebuild(&self, app: &Rc<App>, current: Option<u64>) {
        self.selecting.set(true);
        self.list.remove_all();
        self.rows.borrow_mut().clear();
        for b in app.ordered() {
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

    fn select(&self, b: Option<u64>) {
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
            q.is_empty()
                || row
                    .widget_name()
                    .trim_start_matches("m:")
                    .to_lowercase()
                    .contains(&q)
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
                w.members.show(&app, Some(b));
            }
        });
        self.pending.set(Some(id));
    }

    fn show(&self, app: &Rc<App>, b: Option<u64>) {
        self.list.remove_all();
        self.search.set_text("");
        let Some(b) = b else {
            self.count.set_text("");
            return;
        };
        let Some(network) = app.bufs.borrow().get(&b).map(|b| b.info.network) else {
            return;
        };
        let isup = app.session.isupport(network);
        let me = app
            .nets
            .borrow()
            .get(&network)
            .map(|n| n.info.nick.to_lowercase())
            .unwrap_or_default();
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
            let lab = gtk::Label::builder()
                .label(&m.nick)
                .xalign(0.0)
                .hexpand(true)
                .ellipsize(pango::EllipsizeMode::End)
                .build();
            if app.settings.bool("nick_colors") && m.nick.to_lowercase() != me {
                let c = th.nick_color(&m.nick, dark);
                let esc = |s: &str| glib::markup_escape_text(s);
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
                tip += &format!("\n{h}");
            }
            if let Some(a) = &m.account {
                tip += &format!("\n{}: {a}", tr("account"));
            }
            if m.away {
                tip += &format!("\n{}", tr("away"));
            }
            row.set_tooltip_text(Some(&tip));
            self.list.append(&row);
        }
    }
}

// ---------------------------------------------------------------- testing

/// For testing (SLOPPY_BALLOON_SNAPSHOT=file.png, SLOPPY_BALLOON_SHOW=#channel, and
/// SLOPPY_BALLOON_SAY=text to type there): after a few seconds show the channel, type, save
/// a picture of the window and quit.
pub fn test_hook(app: &Rc<App>) {
    let Ok(path) = std::env::var("SLOPPY_BALLOON_SNAPSHOT") else {
        return;
    };
    let show = std::env::var("SLOPPY_BALLOON_SHOW").unwrap_or_default();
    let say = std::env::var("SLOPPY_BALLOON_SAY").unwrap_or_default();
    let a = Rc::downgrade(app);
    glib::timeout_add_seconds_local_once(6, move || {
        let Some(app) = a.upgrade() else { return };
        let Some(w) = app.window() else { return };
        let found = app
            .bufs
            .borrow()
            .values()
            .find(|b| b.info.name == show)
            .map(|b| b.info.id);
        if found.is_some() {
            w.show_buffer(found);
        }
        if let (Some(b), false) = (found, say.is_empty()) {
            for line in say.split('|') {
                app.send_input(b, line);
            }
        }
        let a = Rc::downgrade(&app);
        glib::timeout_add_seconds_local_once(3, move || {
            let Some(app) = a.upgrade() else { return };
            let Some(w) = app.window() else { return };
            let paintable = gtk::WidgetPaintable::new(Some(&w.win));
            let (width, height) = (w.win.width(), w.win.height());
            let snap = gtk::Snapshot::new();
            paintable.snapshot(&snap, width as f64, height as f64);
            if let Some(node) = snap.to_node()
                && let Some(r) = w.win.native().and_then(|n| n.renderer())
            {
                let tex = r.render_texture(
                    &node,
                    Some(&gtk::graphene::Rect::new(
                        0.0,
                        0.0,
                        width as f32,
                        height as f32,
                    )),
                );
                let _ = tex.save_to_png(&path);
            }
            for (id, b) in app.bufs.borrow().iter() {
                let lines = app.session.lines(*id, 10000).len();
                eprintln!(
                    "buffer {:?} {:?}: {} lines, {} people",
                    b.info.kind,
                    b.info.name,
                    lines,
                    app.session.members(*id).len()
                );
            }
            app.gtk.quit();
        });
    });
}
