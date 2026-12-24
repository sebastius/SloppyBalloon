//! The dialogs: who someone is (WHOIS), a channel's bans, kick and ban, a network to add or
//! edit, removing one, the preferences, and sending a file.

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use adw::prelude::*;
use balloon_core::format::strip;
use balloon_core::http::{UploadListener, UploadResult, upload_to_host};
use balloon_core::model::WhoisInfo;
use gtk::{gdk, glib, pango};
use serde_json::{Map, Value};

use crate::app::App;
use crate::comic::capitalize;
use crate::i18n::{tr, trf};
use crate::theme::{COMIC_THEMES, TEXT_THEMES};
use crate::window::Window;

fn esc(s: &str) -> String {
    glib::markup_escape_text(s).to_string()
}

fn when(t: i64, fmt: &str) -> String {
    glib::DateTime::from_unix_local(t)
        .ok()
        .and_then(|d| d.format(fmt).ok())
        .map(|s| s.to_string())
        .unwrap_or_default()
}

// ---------------------------------------------------------------- whois

fn duration(s: i64) -> String {
    let (d, h, m) = (s / 86400, s % 86400 / 3600, s % 3600 / 60);
    if d > 0 {
        trf(
            "{d} d {h} h",
            &[("d", &d.to_string()), ("h", &h.to_string())],
        )
    } else if h > 0 {
        trf(
            "{h} h {m} min",
            &[("h", &h.to_string()), ("m", &m.to_string())],
        )
    } else if m > 0 {
        trf("{m} min", &[("m", &m.to_string())])
    } else {
        trf("{s} s", &[("s", &s.to_string())])
    }
}

/// Who someone is: the WHOIS answer, as a card.
pub fn whois(w: &Rc<Window>, network: u64, info: &WhoisInfo) {
    let Some(app) = w.app() else { return };
    let nick = info.nick.clone();
    let dlg = adw::Dialog::builder()
        .title(&nick)
        .content_width(460)
        .build();
    let page = adw::PreferencesPage::new();
    let group = adw::PreferencesGroup::new();
    page.add(&group);
    let row = |title: &str, value: Option<String>| {
        let Some(v) = value.filter(|v| !v.is_empty()) else {
            return;
        };
        let r = adw::ActionRow::builder()
            .title(title)
            .subtitle(esc(&strip(v)))
            .subtitle_selectable(true)
            .build();
        r.add_css_class("property");
        group.add(&r);
    };
    if info.whowas {
        group.set_description(Some(&tr("Not online now; this is who last had the name")));
    }
    row(&tr("Name"), info.real_name.clone());
    if let (Some(i), Some(h)) = (&info.ident, &info.hostname) {
        row(&tr("Address"), Some(format!("{nick}!{i}@{h}")));
    }
    row(&tr("Real address"), info.actual_host.clone());
    row(&tr("Logged in as"), info.account.clone());
    row(&tr("Away"), info.away.clone());
    row(&tr("Channels"), info.channels.clone());
    let srv = match (&info.server, &info.server_info) {
        (Some(s), Some(i)) if !i.is_empty() => Some(format!("{s} ({i})")),
        (s, _) => s.clone(),
    };
    row(&tr("Server"), srv);
    if info.secure {
        row(&tr("Connection"), Some(tr("Secure (TLS)")));
    }
    row(
        &tr("Operator"),
        info.operator.as_ref().map(|_| tr("IRC operator")),
    );
    if let Some(idle) = info.idle.filter(|i| *i < 1_000_000_000) {
        row(&tr("Idle"), Some(duration(idle)));
    }
    if let Some(mut logon) = info.logon.filter(|l| *l > 0) {
        if logon > 100_000_000_000 {
            logon /= 1000; // The Lounge gives milliseconds
        }
        row(&tr("Online since"), Some(when(logon, "%Y-%m-%d %H:%M")));
    }
    let head = adw::HeaderBar::new();
    if !app.is_self(network, &nick) && !info.whowas {
        let talk = gtk::Button::with_label(&tr("Private message"));
        talk.add_css_class("suggested-action");
        let (a, d) = (Rc::downgrade(&app), dlg.downgrade());
        talk.connect_clicked(move |_| {
            if let Some(d) = d.upgrade() {
                d.close();
            }
            if let Some(app) = a.upgrade() {
                app.open_query(network, &nick);
            }
        });
        head.pack_start(&talk);
    }
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&head);
    tv.set_content(Some(&page));
    dlg.set_child(Some(&tv));
    dlg.present(Some(&w.win));
}

// ---------------------------------------------------------------- bans

struct BanList {
    app: Weak<App>,
    buffer: u64,
    dlg: adw::Dialog,
    list: gtk::ListBox,
    status: adw::StatusPage,
    stack: gtk::Stack,
    toasts: adw::ToastOverlay,
}

thread_local! {
    static BAN_LISTS: RefCell<Vec<Weak<BanList>>> = const { RefCell::new(Vec::new()) };
    static KICK_BANS: RefCell<Vec<Weak<KickBan>>> = const { RefCell::new(Vec::new()) };
}

/// A channel's ban list: see who is banned, lift bans, add one.
pub fn bans(w: &Rc<Window>, buffer: u64) {
    let Some(app) = w.app() else { return };
    if app.kind_of(buffer) != Some(balloon_core::model::BufferKind::Channel) {
        return;
    }
    let dlg = adw::Dialog::builder()
        .title(trf(
            "Bans in {channel}",
            &[("channel", &app.name_of(buffer))],
        ))
        .content_width(520)
        .content_height(520)
        .build();
    let head = adw::HeaderBar::new();
    let refresh = gtk::Button::builder()
        .icon_name("view-refresh-symbolic")
        .tooltip_text(tr("Ask the server again"))
        .build();
    head.pack_start(&refresh);
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .valign(gtk::Align::Start)
        .build();
    list.add_css_class("boxed-list");
    let status = adw::StatusPage::builder()
        .icon_name("security-high-symbolic")
        .build();
    status.add_css_class("compact");
    let add_row = adw::EntryRow::builder()
        .title(tr("Ban a mask (nick!user@host, * for any part)"))
        .show_apply_button(true)
        .build();
    let add_list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .build();
    add_list.add_css_class("boxed-list");
    add_list.append(&add_row);
    let stack = gtk::Stack::builder().vexpand(true).build();
    stack.add_named(&status, Some("status"));
    stack.add_named(&list, Some("list"));
    let bx = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(18)
        .margin_start(12)
        .margin_end(12)
        .margin_top(12)
        .margin_bottom(12)
        .build();
    bx.append(&stack);
    bx.append(&add_list);
    let clamp = adw::Clamp::builder().child(&bx).maximum_size(600).build();
    let sw = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&clamp)
        .vexpand(true)
        .build();
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&head);
    tv.set_content(Some(&sw));
    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&tv));
    dlg.set_child(Some(&toasts));
    let b = Rc::new(BanList {
        app: Rc::downgrade(&app),
        buffer,
        dlg: dlg.clone(),
        list,
        status,
        stack,
        toasts,
    });
    let me = Rc::downgrade(&b);
    refresh.connect_clicked(move |_| {
        if let Some(me) = me.upgrade() {
            me.load();
        }
    });
    let me = Rc::downgrade(&b);
    add_row.connect_apply(move |r| {
        let Some(me) = me.upgrade() else { return };
        let mut mask = strip(r.text().to_string()).trim().to_string();
        if mask.is_empty() || mask.contains(' ') {
            return;
        }
        if !mask.contains('!') && !mask.contains('@') {
            mask += "!*@*";
        }
        if let Some(app) = me.app.upgrade() {
            app.send_input(me.buffer, &format!("/mode +b {mask}"));
        }
        r.set_text("");
        me.toasts.add_toast(
            adw::Toast::builder()
                .title(esc(&trf("{mask} banned", &[("mask", &mask)])))
                .timeout(3)
                .build(),
        );
        let again = Rc::downgrade(&me);
        glib::timeout_add_local_once(std::time::Duration::from_millis(1500), move || {
            if let Some(me) = again.upgrade() {
                me.load();
            }
        });
    });
    // the dialog keeps the list alive while it is open
    let keep = RefCell::new(Some(b.clone()));
    dlg.connect_closed(move |_| {
        keep.borrow_mut().take();
    });
    BAN_LISTS.with(|l| {
        let mut l = l.borrow_mut();
        l.retain(|x| x.strong_count() > 0);
        l.push(Rc::downgrade(&b));
    });
    b.load();
    dlg.present(Some(&w.win));
}

impl BanList {
    fn load(&self) {
        self.list.remove_all();
        self.status.set_title(&tr("Asking the server…"));
        self.status.set_description(None);
        self.stack.set_visible_child_name("status");
        let Some(app) = self.app.upgrade() else {
            return;
        };
        if !app
            .network_of(self.buffer)
            .is_some_and(|n| app.is_connected(n))
        {
            self.status.set_title(&tr("Not connected"));
            return;
        }
        app.request_bans(self.buffer);
    }

    fn fill(self: &Rc<Self>) {
        self.list.remove_all();
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let bans = app
            .bans
            .borrow()
            .get(&self.buffer)
            .cloned()
            .unwrap_or_default();
        if bans.is_empty() {
            self.status.set_title(&tr("Nobody is banned"));
            self.status.set_description(None);
            self.stack.set_visible_child_name("status");
            return;
        }
        for ban in bans {
            let row = adw::ActionRow::builder()
                .title(esc(&ban.mask))
                .title_selectable(true)
                .build();
            let mut sub = Vec::new();
            if !ban.set_by.is_empty() {
                sub.push(trf(
                    "by {nick}",
                    &[("nick", ban.set_by.split('!').next().unwrap_or(""))],
                ));
            }
            if let Some(t) = ban.time.filter(|t| *t > 0) {
                sub.push(when(t, "%Y-%m-%d %H:%M"));
            }
            row.set_subtitle(&esc(&sub.join(", ")));
            let rm = gtk::Button::builder()
                .icon_name("user-trash-symbolic")
                .tooltip_text(tr("Lift this ban"))
                .valign(gtk::Align::Center)
                .build();
            rm.add_css_class("flat");
            let (me, r, mask) = (Rc::downgrade(self), row.clone(), ban.mask.clone());
            rm.connect_clicked(move |_| {
                let Some(me) = me.upgrade() else { return };
                let Some(app) = me.app.upgrade() else { return };
                app.send_input(me.buffer, &format!("/mode -b {mask}"));
                me.list.remove(&r);
                let empty = {
                    let mut bans = app.bans.borrow_mut();
                    let l = bans.entry(me.buffer).or_default();
                    l.retain(|b| b.mask != mask);
                    l.is_empty()
                };
                if empty {
                    me.fill();
                }
                me.toasts.add_toast(
                    adw::Toast::builder()
                        .title(esc(&trf("Ban on {mask} lifted", &[("mask", &mask)])))
                        .timeout(3)
                        .build(),
                );
            });
            row.add_suffix(&rm);
            self.list.append(&row);
        }
        self.stack.set_visible_child_name("list");
    }
}

/// The ban list of buffer came: into its dialog, if one is open.
pub fn bans_came(buffer: u64) {
    let open: Vec<Rc<BanList>> =
        BAN_LISTS.with(|l| l.borrow().iter().filter_map(Weak::upgrade).collect());
    for b in open
        .into_iter()
        .filter(|b| b.buffer == buffer && b.dlg.parent().is_some())
    {
        b.fill();
    }
}

/// Masks to ban someone by, the likeliest first: by host when it is known, else by nick.
fn ban_masks(nick: &str, host: Option<&str>) -> Vec<String> {
    match host.and_then(|h| h.split_once('@')) {
        Some((user, h)) => {
            vec![
                format!("*!*@{h}"),
                format!("*!{user}@{h}"),
                format!("{nick}!*@*"),
                format!("{nick}!{user}@{h}"),
            ]
        }
        None => vec![format!("{nick}!*@*")],
    }
}

struct KickBan {
    network: u64,
    nick: String,
    mask: Option<adw::EntryRow>,
    pick: gtk::MenuButton,
    masks: RefCell<Vec<String>>,
}

impl KickBan {
    fn set_masks(&self, host: Option<&str>) {
        let Some(entry) = &self.mask else { return };
        let masks = ban_masks(&self.nick, host);
        entry.set_text(&masks[0]);
        let bx = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let pop = gtk::Popover::builder().child(&bx).build();
        for mk in &masks {
            let b = gtk::Button::with_label(mk);
            b.add_css_class("flat");
            if let Some(l) = b.child().and_downcast::<gtk::Label>() {
                l.set_xalign(0.0);
            }
            let (e, p, mk) = (entry.clone(), pop.downgrade(), mk.clone());
            b.connect_clicked(move |_| {
                e.set_text(&mk);
                if let Some(p) = p.upgrade() {
                    p.popdown();
                }
            });
            bx.append(&b);
        }
        self.pick.set_popover(Some(&pop));
        self.pick.set_visible(masks.len() > 1);
        *self.masks.borrow_mut() = masks;
    }
}

/// Someone's user@host came (asked for a ban mask).
pub fn user_host(app: &App, network: u64, nick: &str, host: &str) {
    let open: Vec<Rc<KickBan>> =
        KICK_BANS.with(|l| l.borrow().iter().filter_map(Weak::upgrade).collect());
    for k in open {
        if k.network != network || app.lower(network, nick) != app.lower(network, &k.nick) {
            continue;
        }
        let Some(entry) = &k.mask else { continue };
        entry.set_title(&tr("Ban mask"));
        let first = k.masks.borrow().first().cloned().unwrap_or_default();
        let typed = entry.text().to_string();
        k.set_masks(Some(host));
        if typed != first {
            entry.set_text(&typed); // edited by hand: kept
        }
    }
}

/// Kick and/or ban someone: the ban mask can be edited, the kick gets a reason.
pub fn kick_ban(w: &Rc<Window>, buffer: u64, nick: &str, kick: bool, ban: bool) {
    let Some(app) = w.app() else { return };
    let Some(network) = app.network_of(buffer) else {
        return;
    };
    let heading = if kick && ban {
        "Kick and ban {nick}?"
    } else if kick {
        "Kick {nick}?"
    } else {
        "Ban {nick}?"
    };
    let dlg = adw::AlertDialog::builder()
        .heading(trf(heading, &[("nick", nick)]))
        .build();
    let group = adw::PreferencesGroup::new();
    let pick = gtk::MenuButton::builder()
        .icon_name("view-more-symbolic")
        .valign(gtk::Align::Center)
        .tooltip_text(tr("Other masks"))
        .visible(false)
        .build();
    pick.add_css_class("flat");
    let mask = ban.then(|| {
        adw::EntryRow::builder()
            .title(tr("Ban mask"))
            .activates_default(true)
            .build()
    });
    let kb = Rc::new(KickBan {
        network,
        nick: nick.to_string(),
        mask: mask.clone(),
        pick: pick.clone(),
        masks: RefCell::default(),
    });
    if let Some(m) = &mask {
        m.add_suffix(&pick);
        let l = app.lower(network, nick);
        let host = app
            .session
            .members(buffer)
            .into_iter()
            .find(|m| app.lower(network, &m.nick) == l)
            .and_then(|m| m.host);
        kb.set_masks(host.as_deref());
        group.add(m);
        if !host.is_some_and(|h| h.contains('@')) && app.is_connected(network) {
            // not known yet: ask the server quietly, and put the better mask in when it comes
            m.set_title(&tr("Ban mask (looking up the host…)"));
            KICK_BANS.with(|k| {
                let mut k = k.borrow_mut();
                k.retain(|x| x.strong_count() > 0);
                k.push(Rc::downgrade(&kb));
            });
            app.lookup_host(network, nick);
        }
    }
    let reason = kick.then(|| {
        adw::EntryRow::builder()
            .title(tr("Reason (optional)"))
            .activates_default(true)
            .build()
    });
    if let Some(r) = &reason {
        group.add(r);
    }
    dlg.set_extra_child(Some(&group));
    let label = if kick && ban {
        tr("Kick and ban")
    } else if kick {
        tr("Kick")
    } else {
        tr("Ban")
    };
    dlg.add_responses(&[("cancel", &tr("Cancel")), ("go", &label)]);
    dlg.set_response_appearance("go", adw::ResponseAppearance::Destructive);
    dlg.set_default_response(Some("go"));
    dlg.set_close_response("cancel");
    let a = Rc::downgrade(&app);
    let nick = nick.to_string();
    dlg.connect_response(None, move |_, resp| {
        let _keep = &kb;
        let Some(app) = a.upgrade() else { return };
        if resp != "go" {
            return;
        }
        if let Some(m) = &mask {
            let mask = m.text().trim().to_string();
            if !mask.is_empty() && !mask.contains(' ') {
                app.send_input(buffer, &format!("/mode +b {mask}"));
            }
        }
        if let Some(r) = &reason {
            let reason = r.text().split_whitespace().collect::<Vec<_>>().join(" ");
            let cmd = if reason.is_empty() {
                format!("/kick {nick}")
            } else {
                format!("/kick {nick} {reason}")
            };
            app.send_input(buffer, &cmd);
        }
    });
    dlg.present(Some(&w.win));
}

// ---------------------------------------------------------------- small questions

/// One line to type, with OK and Cancel.
pub fn ask(
    w: &impl IsA<gtk::Widget>,
    heading: &str,
    body: &str,
    text: &str,
    ok: &str,
    done: impl Fn(String) + 'static,
) {
    let e = gtk::Entry::builder()
        .text(text)
        .activates_default(true)
        .build();
    let d = adw::AlertDialog::builder()
        .heading(heading)
        .body(body)
        .extra_child(&e)
        .build();
    d.add_responses(&[("cancel", &tr("Cancel")), ("ok", ok)]);
    d.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("ok"));
    d.set_close_response("cancel");
    d.connect_response(None, move |_, resp| {
        if resp == "ok" {
            done(e.text().trim().to_string());
        }
    });
    d.present(Some(w));
}

thread_local! {
    /// The accounts whose login dialog is open: one at a time.
    static ASKING_LOGIN: RefCell<Vec<String>> = RefCell::default();
}

/// The Lounge did not let us in: ask for the password (there is none, or it was wrong, or the
/// session token could not be read, as in a Flatpak with its own keyring) and try again.
pub fn lounge_login(app: &Rc<App>, id: &str) {
    let Some(w) = app.window() else { return };
    let Some(cfg) = app.settings.network(id) else {
        return;
    };
    if ASKING_LOGIN.with(|a| a.borrow().iter().any(|x| x == id)) {
        return;
    }
    let s = |k: &str| cfg.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let matrix = s("type") == "matrix";
    let url = if matrix { s("homeserver") } else { s("url") };
    let words = [("user", s("user")), ("url", url)];
    let words: Vec<(&str, &str)> = words.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let body = if s("password").is_empty() {
        trf(
            "Sloppy Balloon is not logged in as {user} on {url}. Enter your password once; after that only a session token is kept.",
            &words,
        )
    } else {
        trf(
            "The password for {user} on {url} was not accepted. Try again?",
            &words,
        )
    };
    let e = gtk::PasswordEntry::builder()
        .show_peek_icon(true)
        .activates_default(true)
        .placeholder_text(tr("Password"))
        .build();
    let d = adw::AlertDialog::builder()
        .heading(if matrix {
            tr("Log in to Matrix")
        } else {
            tr("Log in to The Lounge")
        })
        .body(body)
        .extra_child(&e)
        .build();
    d.add_responses(&[("cancel", &tr("Cancel"))]);
    if matrix {
        d.add_response("browser", &tr("Log in in browser"));
    }
    d.add_response("ok", &tr("Log in"));
    d.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("ok"));
    d.set_close_response("cancel");
    ASKING_LOGIN.with(|a| a.borrow_mut().push(id.to_string()));
    let (a, id) = (Rc::downgrade(app), id.to_string());
    d.connect_response(None, move |_, resp| {
        ASKING_LOGIN.with(|x| x.borrow_mut().retain(|x| *x != id));
        let mut password = e.text().to_string();
        if resp == "browser" {
            // no password: the core logs in in the browser
            password.clear();
        } else if resp != "ok" || password.is_empty() {
            return;
        }
        if let Some(app) = a.upgrade()
            && let Some(mut cfg) = app.settings.network(&id)
        {
            cfg.insert("password".into(), password.into());
            let kept = if matrix { "session" } else { "token" };
            cfg.insert(kept.into(), "".into());
            app.save_network(cfg, false);
        }
    });
    d.present(Some(&w.win));
}

pub fn remove_network(app: &Rc<App>, network: u64) {
    let Some(id) = app.config_id_of(network) else {
        return;
    };
    let Some(cfg) = app.settings.network(&id) else {
        return;
    };
    let name = ["name", "host"]
        .iter()
        .find_map(|k| {
            cfg.get(*k)
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or("?")
        .to_string();
    let d = adw::AlertDialog::builder()
        .heading(trf("Remove {name}?", &[("name", &name)]))
        .body(tr(
            "The connection is closed and the network is removed from Sloppy Balloon.",
        ))
        .build();
    d.add_responses(&[("cancel", &tr("Cancel")), ("remove", &tr("Remove"))]);
    d.set_response_appearance("remove", adw::ResponseAppearance::Destructive);
    let a = Rc::downgrade(app);
    d.connect_response(None, move |_, resp| {
        if let Some(app) = a.upgrade()
            && resp == "remove"
        {
            app.remove_network_now(&id);
        }
    });
    d.present(app.window().map(|w| w.win.clone()).as_ref());
}

// ---------------------------------------------------------------- the network editor

fn sv(c: &Map<String, Value>, k: &str) -> String {
    match c.get(k) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

/// Add (cfg None) or edit an IRC network or a The Lounge account; done after saving.
pub fn network_dialog(app: &Rc<App>, cfg: Option<Map<String, Value>>, parent: Option<gtk::Widget>) {
    network_dialog_then(app, cfg, parent, || {});
}

pub fn network_dialog_then(
    app: &Rc<App>,
    cfg: Option<Map<String, Value>>,
    parent: Option<gtk::Widget>,
    done: impl Fn() + 'static,
) {
    let new = cfg.is_none();
    let c = cfg.unwrap_or_else(|| {
        serde_json::json!({"type": "irc", "tls": true, "verify_tls": true, "port": 6697, "autoconnect": true})
            .as_object()
            .cloned()
            .unwrap_or_default()
    });
    let flag = |k: &str| c.get(k).and_then(Value::as_bool).unwrap_or(true);
    let dlg = adw::Dialog::builder()
        .title(if new {
            tr("Add network")
        } else {
            tr("Edit network")
        })
        .content_width(520)
        .content_height(680)
        .build();
    let tv = adw::ToolbarView::new();
    let hb = adw::HeaderBar::builder()
        .show_end_title_buttons(false)
        .show_start_title_buttons(false)
        .build();
    let cancel = gtk::Button::with_label(&tr("Cancel"));
    let d = dlg.downgrade();
    cancel.connect_clicked(move |_| {
        if let Some(d) = d.upgrade() {
            d.close();
        }
    });
    hb.pack_start(&cancel);
    let save = gtk::Button::with_label(&if new { tr("Add") } else { tr("Save") });
    save.add_css_class("suggested-action");
    hb.pack_end(&save);
    tv.add_top_bar(&hb);
    let page = adw::PreferencesPage::new();
    tv.set_content(Some(&page));
    dlg.set_child(Some(&tv));

    let entry =
        |title: String, text: String| adw::EntryRow::builder().title(title).text(text).build();
    let password = |title: String, text: String| {
        adw::PasswordEntryRow::builder()
            .title(title)
            .text(text)
            .build()
    };
    let switch =
        |title: String, on: bool| adw::SwitchRow::builder().title(title).active(on).build();

    let g = adw::PreferencesGroup::new();
    let kind = adw::ComboRow::builder()
        .title(tr("Kind"))
        .model(&gtk::StringList::new(&[
            &tr("IRC server"),
            &tr("The Lounge account"),
            &tr("Matrix account"),
        ]))
        .build();
    let lounge_now = sv(&c, "type") == "lounge";
    let matrix_now = sv(&c, "type") == "matrix";
    kind.set_selected(if matrix_now {
        2
    } else if lounge_now {
        1
    } else {
        0
    });
    g.add(&kind);
    let name = entry(tr("Name"), sv(&c, "name"));
    g.add(&name);
    page.add(&g);

    let irc = adw::PreferencesGroup::builder().title(tr("Server")).build();
    let host = entry(tr("Address"), sv(&c, "host"));
    irc.add(&host);
    let port = adw::SpinRow::with_range(1.0, 65535.0, 1.0);
    port.set_title(&tr("Port"));
    port.set_value(sv(&c, "port").parse::<f64>().unwrap_or(6697.0));
    irc.add(&port);
    let tls = switch(tr("Use TLS"), flag("tls"));
    irc.add(&tls);
    let verify = switch(tr("Check the certificate"), flag("verify_tls"));
    verify.set_subtitle(&tr("Turn off only for self-signed certificates"));
    irc.add(&verify);
    let server_pw = password(
        tr("Server password (optional)"),
        if lounge_now || matrix_now {
            String::new()
        } else {
            sv(&c, "password")
        },
    );
    irc.add(&server_pw);
    page.add(&irc);

    let who = adw::PreferencesGroup::builder().title(tr("You")).build();
    let nick = entry(tr("Nickname"), sv(&c, "nick"));
    who.add(&nick);
    let alt = entry(tr("Alternative nickname"), sv(&c, "alt_nick"));
    who.add(&alt);
    let user = entry(tr("User name"), sv(&c, "username"));
    who.add(&user);
    let real = entry(tr("Real name"), sv(&c, "realname"));
    who.add(&real);
    page.add(&who);

    let auth = adw::PreferencesGroup::builder()
        .title(tr("Log in with SASL"))
        .description(tr("For a registered nickname (NickServ account)"))
        .build();
    let sasl_user = entry(tr("Account"), sv(&c, "sasl_user"));
    auth.add(&sasl_user);
    let sasl_pw = password(tr("Password"), sv(&c, "sasl_password"));
    auth.add(&sasl_pw);
    page.add(&auth);

    let chans = adw::PreferencesGroup::builder()
        .title(tr("On connect"))
        .build();
    let joined: Vec<String> = c
        .get("autojoin")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(String::from)
        .collect();
    let autojoin = entry(
        tr("Join channels (space separated, “#chan key” with a key)"),
        joined.join(" "),
    );
    chans.add(&autojoin);
    let perf: Vec<String> = c
        .get("perform")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(String::from)
        .collect();
    let perform = entry(tr("Commands (separated by ;)"), perf.join("; "));
    chans.add(&perform);
    page.add(&chans);

    let lounge = adw::PreferencesGroup::builder()
        .title("The Lounge")
        .description(tr(
            "Log in to your The Lounge (v4) account: all its networks, channels and history, and you stay connected when this computer is off. After the first login only a session token is kept.",
        ))
        .build();
    let url = entry(
        tr("Address (e.g. https://lounge.example.org)"),
        sv(&c, "url"),
    );
    lounge.add(&url);
    let luser = entry(tr("User name"), sv(&c, "user"));
    lounge.add(&luser);
    let has_token = !sv(&c, "token").is_empty();
    let lpw = password(
        if has_token {
            tr("Password (only to log in again)")
        } else {
            tr("Password")
        },
        if lounge_now {
            sv(&c, "password")
        } else {
            String::new()
        },
    );
    lounge.add(&lpw);
    let lverify = switch(tr("Check the certificate"), flag("verify_tls"));
    lounge.add(&lverify);
    page.add(&lounge);

    let matrix = adw::PreferencesGroup::builder()
        .title("Matrix")
        .description(tr(
            "Log in to your Matrix account: its rooms, private conversations and history, encrypted ones too. Leave the password empty to log in in your browser, when your server works that way. After the first login only a session is kept.",
        ))
        .build();
    let homeserver = entry(tr("Server (e.g. matrix.org)"), sv(&c, "homeserver"));
    matrix.add(&homeserver);
    let muser = entry(
        tr("User name"),
        if matrix_now {
            sv(&c, "user")
        } else {
            String::new()
        },
    );
    matrix.add(&muser);
    let has_session = !sv(&c, "session").is_empty();
    let mpw = password(
        if has_session {
            tr("Password (only to log in again)")
        } else {
            tr("Password")
        },
        if matrix_now && !has_session {
            sv(&c, "password")
        } else {
            String::new()
        },
    );
    matrix.add(&mpw);
    page.add(&matrix);

    let g = adw::PreferencesGroup::new();
    let auto = switch(tr("Connect at start"), flag("autoconnect"));
    g.add(&auto);
    page.add(&g);

    let validate = {
        let (kind, url, host, nick, save, hs) = (
            kind.clone(),
            url.clone(),
            host.clone(),
            nick.clone(),
            save.clone(),
            homeserver.clone(),
        );
        Rc::new(move || {
            // (no user name: logging in in the browser)
            let ok = if kind.selected() == 2 {
                !hs.text().trim().is_empty()
            } else if kind.selected() == 1 {
                !url.text().trim().is_empty()
            } else {
                !host.text().trim().is_empty() && !nick.text().trim().is_empty()
            };
            save.set_sensitive(ok);
        })
    };
    let kind_changed = {
        let (kind, irc, who, auth, chans, lounge, matrix, v) = (
            kind.clone(),
            irc.clone(),
            who.clone(),
            auth.clone(),
            chans.clone(),
            lounge.clone(),
            matrix.clone(),
            validate.clone(),
        );
        Rc::new(move || {
            let k = kind.selected();
            for g in [&irc, &who, &auth, &chans] {
                g.set_visible(k == 0);
            }
            lounge.set_visible(k == 1);
            matrix.set_visible(k == 2);
            v();
        })
    };
    kind_changed();
    let k = kind_changed.clone();
    kind.connect_selected_notify(move |_| k());
    for e in [&host, &nick, &url, &homeserver, &muser] {
        let v = validate.clone();
        e.connect_changed(move |_| v());
    }
    let p = port.clone();
    tls.connect_active_notify(move |t| {
        let v = p.value() as i64;
        if t.is_active() && v == 6667 {
            p.set_value(6697.0);
        } else if !t.is_active() && v == 6697 {
            p.set_value(6667.0);
        }
    });

    let a = Rc::downgrade(app);
    let d = dlg.downgrade();
    save.connect_clicked(move |_| {
        let Some(app) = a.upgrade() else { return };
        let mut c = c.clone();
        let txt = |e: &adw::EntryRow| e.text().trim().to_string();
        c.insert("name".into(), txt(&name).into());
        c.insert("autoconnect".into(), auto.is_active().into());
        if kind.selected() == 2 {
            c.insert("type".into(), "matrix".into());
            let (hs, mu) = (txt(&homeserver), txt(&muser));
            let changed = Some(hs.as_str()) != c.get("homeserver").and_then(Value::as_str)
                || Some(mu.as_str()) != c.get("user").and_then(Value::as_str);
            if changed {
                // another account: a fresh session and store
                c.insert("session".into(), "".into());
                if let Some(id) = c.get("id").and_then(Value::as_str) {
                    let _ = std::fs::remove_dir_all(App::matrix_store(id));
                }
            }
            c.insert("homeserver".into(), hs.into());
            c.insert("user".into(), mu.into());
            if !mpw.text().is_empty() {
                c.insert("password".into(), mpw.text().to_string().into());
                c.insert("session".into(), "".into());
            }
            if txt(&name).is_empty() {
                c.insert("name".into(), "Matrix".into());
            }
        } else if kind.selected() == 1 {
            c.insert("type".into(), "lounge".into());
            c.insert("url".into(), txt(&url).into());
            let new_user = txt(&luser);
            if Some(new_user.as_str()) != c.get("user").and_then(Value::as_str) {
                c.insert("token".into(), "".into());
            }
            c.insert("user".into(), new_user.into());
            if !lpw.text().is_empty() {
                c.insert("password".into(), lpw.text().to_string().into());
                c.insert("token".into(), "".into());
            }
            c.insert("verify_tls".into(), lverify.is_active().into());
            if txt(&name).is_empty() {
                c.insert("name".into(), "The Lounge".into());
            }
        } else {
            c.insert("type".into(), "irc".into());
            c.insert("host".into(), txt(&host).into());
            c.insert("port".into(), (port.value() as i64).into());
            c.insert("tls".into(), tls.is_active().into());
            c.insert("verify_tls".into(), verify.is_active().into());
            c.insert("password".into(), server_pw.text().to_string().into());
            c.insert(
                "nick".into(),
                txt(&nick).split_whitespace().next().unwrap_or("").into(),
            );
            c.insert("alt_nick".into(), txt(&alt).into());
            c.insert("username".into(), txt(&user).into());
            c.insert("realname".into(), txt(&real).into());
            c.insert("sasl_user".into(), txt(&sasl_user).into());
            c.insert("sasl_password".into(), sasl_pw.text().to_string().into());
            let mut aj: Vec<String> = Vec::new();
            let mut cur = String::new();
            for w in autojoin.text().split_whitespace() {
                if w.starts_with(['#', '&', '+', '!']) {
                    cur = w.to_string();
                    aj.push(cur.clone());
                } else if let Some(last) = aj.last_mut() {
                    *last = format!("{cur} {w}");
                }
            }
            c.insert("autojoin".into(), aj.into());
            let pf: Vec<String> = perform
                .text()
                .split(';')
                .map(str::trim)
                .filter(|x| !x.is_empty())
                .map(String::from)
                .collect();
            c.insert("perform".into(), pf.into());
        }
        app.save_network(c, new);
        if let Some(d) = d.upgrade() {
            d.close();
        }
        done();
    });
    let parent = parent.or_else(|| app.window().map(|w| w.win.clone().upcast()));
    dlg.present(parent.as_ref());
}

// ---------------------------------------------------------------- preferences

fn combo(
    title: &str,
    options: Vec<(String, String)>,
    current: &str,
    changed: impl Fn(String) + 'static,
) -> adw::ComboRow {
    let labels: Vec<&str> = options.iter().map(|(_, l)| l.as_str()).collect();
    let row = adw::ComboRow::builder()
        .title(title)
        .model(&gtk::StringList::new(&labels))
        .build();
    let i = options.iter().position(|(v, _)| v == current).unwrap_or(0);
    row.set_selected(i as u32);
    row.connect_selected_notify(move |r| {
        if let Some((v, _)) = options.get(r.selected() as usize) {
            changed(v.clone());
        }
    });
    row
}

fn opts(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter().map(|(v, l)| (v.to_string(), tr(l))).collect()
}

pub fn preferences(app: &Rc<App>) {
    let s = app.settings.clone();
    let dlg = adw::PreferencesDialog::builder()
        .title(tr("Preferences"))
        .search_enabled(true)
        .build();
    let weak = Rc::downgrade(app);
    let with = move |f: fn(&Rc<App>)| {
        let w = weak.clone();
        move || {
            if let Some(a) = w.upgrade() {
                f(&a);
            }
        }
    };
    let restyle = with(|a| a.restyle());
    let rebuild = with(|a| a.rebuild_comics());
    let set = |key: &'static str, after: Option<Rc<dyn Fn()>>| {
        let s = s.clone();
        move |v: String| {
            s.set(key, v.into());
            if let Some(f) = &after {
                f();
            }
        }
    };
    let switch =
        |title: &str, key: &'static str, subtitle: Option<&str>, after: Option<Rc<dyn Fn()>>| {
            let row = adw::SwitchRow::builder()
                .title(title)
                .active(s.bool(key))
                .build();
            if let Some(sub) = subtitle {
                row.set_subtitle(sub);
            }
            let s = s.clone();
            row.connect_active_notify(move |r| {
                s.set(key, r.is_active().into());
                if let Some(f) = &after {
                    f();
                }
            });
            row
        };
    let rs: Rc<dyn Fn()> = Rc::new(restyle);
    let rb: Rc<dyn Fn()> = Rc::new(rebuild);

    // ---- appearance
    let page = adw::PreferencesPage::builder()
        .title(tr("Appearance"))
        .icon_name("applications-graphics-symbolic")
        .build();
    let g = adw::PreferencesGroup::builder().title(tr("Style")).build();
    g.add(&combo(
        &tr("Colour scheme"),
        opts(&[
            ("system", "Follow the system"),
            ("light", "Light"),
            ("dark", "Dark"),
        ]),
        &s.str("color_scheme"),
        set(
            "color_scheme",
            Some(Rc::new(with(|a| a.apply_color_scheme()))),
        ),
    ));
    let lang = combo(
        &tr("Language"),
        vec![
            ("auto".into(), tr("Automatic")),
            ("en".into(), "English".into()),
            ("nl".into(), "Nederlands".into()),
        ],
        &s.str("language"),
        set("language", None),
    );
    lang.set_subtitle(&tr("Takes effect after a restart"));
    g.add(&lang);
    page.add(&g);
    let g = adw::PreferencesGroup::builder()
        .title(tr("Text view"))
        .build();
    g.add(&combo(
        &tr("Theme"),
        TEXT_THEMES
            .iter()
            .map(|t| (t.key.to_string(), tr(t.name)))
            .collect(),
        &s.str("text_theme"),
        set("text_theme", Some(rs.clone())),
    ));
    let fr = adw::ActionRow::builder().title(tr("Font")).build();
    let fb = gtk::FontDialogButton::builder()
        .dialog(
            &gtk::FontDialog::builder()
                .title(tr("Text view font"))
                .build(),
        )
        .valign(gtk::Align::Center)
        .build();
    fb.set_font_desc(&pango::FontDescription::from_string(&s.str("text_font")));
    let (s2, r2) = (s.clone(), rs.clone());
    fb.connect_font_desc_notify(move |b| {
        if let Some(fd) = b.font_desc() {
            s2.set("text_font", fd.to_string().into());
            r2();
        }
    });
    fr.add_suffix(&fb);
    g.add(&fr);
    g.add(&switch(
        &tr("Show timestamps"),
        "show_timestamps",
        None,
        Some(rs.clone()),
    ));
    let ts = adw::EntryRow::builder()
        .title(tr("Timestamp format (strftime)"))
        .text(s.str("timestamp_format"))
        .show_apply_button(true)
        .build();
    let (s2, r2) = (s.clone(), rs.clone());
    ts.connect_apply(move |r| {
        let t = r.text().to_string();
        s2.set(
            "timestamp_format",
            if t.is_empty() {
                "%H:%M".into()
            } else {
                t.into()
            },
        );
        r2();
    });
    g.add(&ts);
    g.add(&switch(
        &tr("Coloured nicknames"),
        "nick_colors",
        None,
        Some(rs.clone()),
    ));
    g.add(&switch(
        &tr("mIRC colours"),
        "mirc_colors",
        Some(&tr("Show the colours people use in their messages")),
        Some(rs.clone()),
    ));
    g.add(&combo(
        &tr("Joins, parts and nick changes"),
        opts(&[
            ("compact", "Folded into one line"),
            ("show", "Show"),
            ("hide", "Hide"),
        ]),
        &s.str("joins"),
        set("joins", Some(rs.clone())),
    ));
    let irc_changed: Rc<dyn Fn()> = Rc::new(with(|a| a.irc_settings_changed()));
    g.add(&switch(
        &tr("Show the message of the day"),
        "show_motd",
        None,
        Some(irc_changed.clone()),
    ));
    page.add(&g);
    dlg.add(&page);

    // ---- comic
    let page = adw::PreferencesPage::builder()
        .title(tr("Comic"))
        .icon_name("balloon-symbolic")
        .build();
    let g = adw::PreferencesGroup::builder()
        .title(tr("Comic"))
        .description(tr("Every channel can be shown as a comic strip, in the manner of Microsoft Comic Chat (1996): faces and gestures follow from what people write."))
        .build();
    g.add(&combo(
        &tr("New channels open as"),
        opts(&[("comic", "Comic"), ("text", "Text")]),
        &s.str("default_view"),
        set("default_view", None),
    ));
    let spin = |title: &str,
                key: &'static str,
                lo: f64,
                hi: f64,
                step: f64,
                digits: u32,
                sub: &str,
                after: Rc<dyn Fn()>| {
        let row = adw::SpinRow::with_range(lo, hi, step);
        row.set_title(title);
        row.set_digits(digits);
        row.set_value(s.get(key).as_f64().unwrap_or(lo));
        row.set_subtitle(sub);
        let s = s.clone();
        row.connect_value_notify(move |r| {
            let v = r.value();
            s.set(
                key,
                if digits > 0 {
                    v.into()
                } else {
                    (v as i64).into()
                },
            );
            after();
        });
        row
    };
    g.add(&spin(
        &tr("Panels per row"),
        "comic_panels_per_row",
        1.0,
        6.0,
        1.0,
        0,
        &tr("as in Comic Chat: square panels, sized so whole rows fit the window"),
        rs.clone(),
    ));
    let fr = adw::ActionRow::builder()
        .title(tr("Balloon lettering"))
        .build();
    let fb = gtk::FontDialogButton::builder()
        .dialog(
            &gtk::FontDialog::builder()
                .title(tr("Balloon lettering"))
                .build(),
        )
        .level(gtk::FontLevel::Family)
        .valign(gtk::Align::Center)
        .build();
    fb.set_font_desc(&pango::FontDescription::from_string(&s.str("comic_font")));
    let (s2, r2) = (s.clone(), rb.clone());
    fb.connect_font_desc_notify(move |b| {
        if let Some(f) = b.font_desc().and_then(|fd| fd.family()) {
            s2.set("comic_font", f.to_string().into());
            r2();
        }
    });
    fr.add_suffix(&fb);
    g.add(&fr);
    g.add(&spin(
        &tr("Lettering size"),
        "comic_font_size",
        8.0,
        16.0,
        0.5,
        1,
        &tr("Smaller letters fit more in a panel"),
        rb.clone(),
    ));
    g.add(&combo(
        &tr("Paper"),
        COMIC_THEMES
            .iter()
            .map(|t| (t.key.to_string(), tr(t.name)))
            .collect(),
        &s.str("comic_theme"),
        set("comic_theme", Some(rs.clone())),
    ));
    g.add(&combo(
        &tr("Dark comic"),
        opts(&[
            ("system", "Follow the system"),
            ("dark", "Always"),
            ("light", "Never"),
        ]),
        &s.str("comic_dark"),
        set("comic_dark", Some(rs.clone())),
    ));
    let bg = combo(
        &tr("Default background"),
        app.art
            .backgrounds()
            .into_iter()
            .map(|b| (b.clone(), capitalize(&b)))
            .collect(),
        &Some(s.str("default_background"))
            .filter(|b| !b.is_empty())
            .unwrap_or_else(|| app.art.default_background()),
        set("default_background", Some(rs.clone())),
    );
    bg.set_subtitle(&tr("Each channel can have its own, in the channel menu"));
    g.add(&bg);
    g.add(&switch(
        &tr("Name tags"),
        "name_tags",
        Some(&tr("Nicknames under the characters")),
        Some(rs.clone()),
    ));
    g.add(&switch(
        &tr("Extra emotion rules"),
        "extra_rules",
        Some(&tr(
            "Also :D, :p, wow, meh, \\o/, idk… (Comic Chat itself only knew a few)",
        )),
        Some(rb.clone()),
    ));
    page.add(&g);
    let g = adw::PreferencesGroup::builder().title(tr("You")).build();
    let a = Rc::downgrade(app);
    g.add(&combo(
        &tr("Your character"),
        app.art
            .names()
            .into_iter()
            .map(|n| (n.clone(), capitalize(&n)))
            .collect(),
        &app.cast.self_look(),
        move |v| {
            if let Some(a) = a.upgrade() {
                a.set_my_character(&v, Some(false));
            }
        },
    ));
    g.add(&switch(
        &tr("Announce your character"),
        "announce_character",
        Some(&tr(
            "Say “# Appears as …” when you pick one, so other Comic Chat clients draw you the same",
        )),
        None,
    ));
    page.add(&g);
    dlg.add(&page);

    // ---- files and previews
    let page = adw::PreferencesPage::builder()
        .title(tr("Files"))
        .icon_name("mail-attachment-symbolic")
        .build();
    let g = adw::PreferencesGroup::builder()
        .title(tr("Sending files"))
        .description(tr("Paste a picture, drop a file on the window or use the paperclip: the file is uploaded and its link is put in your message line. Networks of The Lounge use its own uploader when the server allows it; other networks use the file host below. Anyone with the link can open the file."))
        .build();
    let host = Rc::new(RefCell::new(None::<adw::ComboRow>));
    let explain = {
        let (s, host) = (s.clone(), host.clone());
        Rc::new(move || {
            if let Some(h) = &*host.borrow() {
                h.set_subtitle(&host_description(
                    &s.str("upload_host"),
                    &s.str("litterbox_time"),
                ));
            }
        })
    };
    let ex: Rc<dyn Fn()> = explain.clone();
    let h = combo(
        &tr("File host"),
        vec![
            ("catbox".into(), "catbox.moe".into()),
            ("litterbox".into(), tr("Litterbox (temporary)")),
        ],
        &s.str("upload_host"),
        set("upload_host", Some(ex.clone())),
    );
    *host.borrow_mut() = Some(h.clone());
    explain();
    g.add(&h);
    g.add(&combo(
        &tr("Litterbox keeps files for"),
        ["1h", "12h", "24h", "72h"]
            .iter()
            .map(|t| {
                (
                    t.to_string(),
                    format!("{} {}", t.trim_end_matches('h'), tr("hours")),
                )
            })
            .collect(),
        &s.str("litterbox_time"),
        set("litterbox_time", Some(ex)),
    ));
    page.add(&g);
    let g = adw::PreferencesGroup::builder()
        .title(tr("Previews"))
        .description(tr("To show a preview, Sloppy Balloon fetches the link. That tells the site that you saw it, so previews are off unless you turn them on."))
        .build();
    let pc: Rc<dyn Fn()> = Rc::new(with(|a| a.previews_changed()));
    g.add(&switch(
        &tr("Show pictures"),
        "image_previews",
        Some(&tr(
            "Linked pictures under the message, and as a panel of their own in the comic",
        )),
        Some(pc.clone()),
    ));
    g.add(&switch(
        &tr("Show link previews"),
        "link_previews",
        Some(&tr("Title, summary and picture of a linked page")),
        Some(pc),
    ));
    page.add(&g);
    let g = adw::PreferencesGroup::builder().title(tr("Matrix")).build();
    g.add(&switch(
        &tr("Let others see when you are typing"),
        "send_typing",
        None,
        None,
    ));
    page.add(&g);
    dlg.add(&page);

    // ---- notifications
    let page = adw::PreferencesPage::builder()
        .title(tr("Notifications"))
        .icon_name("preferences-system-notifications-symbolic")
        .build();
    let g = adw::PreferencesGroup::builder()
        .title(tr("Notifications"))
        .build();
    g.add(&switch(
        &tr("Notify when someone mentions you"),
        "notifications",
        None,
        None,
    ));
    g.add(&switch(
        &tr("Notify on private messages"),
        "notify_queries",
        None,
        None,
    ));
    let words: Vec<String> = s
        .get("highlight_words")
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(String::from)
        .collect();
    let hw = adw::EntryRow::builder()
        .title(tr("Extra highlight words (comma separated)"))
        .text(words.join(", "))
        .show_apply_button(true)
        .build();
    let (s2, ic) = (s.clone(), irc_changed.clone());
    hw.connect_apply(move |r| {
        let w: Vec<Value> = r
            .text()
            .split(',')
            .map(str::trim)
            .filter(|w| !w.is_empty())
            .map(|w| w.into())
            .collect();
        s2.set("highlight_words", Value::Array(w));
        ic();
    });
    g.add(&hw);
    page.add(&g);
    let g = adw::PreferencesGroup::builder().title(tr("Logs")).build();
    g.add(&switch(
        &tr("Keep logs"),
        "logging",
        Some(&tr(
            "Plain text files in ~/.local/share/sloppy-balloon/logs",
        )),
        None,
    ));
    page.add(&g);
    dlg.add(&page);

    // ---- networks
    let page = adw::PreferencesPage::builder()
        .title(tr("Networks"))
        .icon_name("network-server-symbolic")
        .build();
    let group = adw::PreferencesGroup::builder()
        .title(tr("Networks"))
        .build();
    let add = gtk::Button::builder()
        .icon_name("list-add-symbolic")
        .valign(gtk::Align::Center)
        .tooltip_text(tr("Add network"))
        .build();
    add.add_css_class("flat");
    group.set_header_suffix(Some(&add));
    page.add(&group);
    dlg.add(&page);
    let rows: Rc<RefCell<Vec<adw::ActionRow>>> = Rc::default();
    let fill: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::default();
    let f = {
        let (a, group, rows, fill2, d) = (
            Rc::downgrade(app),
            group.clone(),
            rows.clone(),
            fill.clone(),
            dlg.downgrade(),
        );
        Rc::new(move || {
            let Some(app) = a.upgrade() else { return };
            for r in rows.borrow_mut().drain(..) {
                group.remove(&r);
            }
            for cfg in app.settings.networks() {
                let sub = if sv(&cfg, "type") == "lounge" {
                    format!("The Lounge · {}", sv(&cfg, "url"))
                } else {
                    let tls = if cfg.get("tls").and_then(Value::as_bool).unwrap_or(true) {
                        " · TLS"
                    } else {
                        ""
                    };
                    format!("{}:{}{tls}", sv(&cfg, "host"), sv(&cfg, "port"))
                };
                let title = Some(sv(&cfg, "name"))
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| sv(&cfg, "host"));
                let row = adw::ActionRow::builder()
                    .title(esc(&title))
                    .subtitle(esc(&sub))
                    .activatable(true)
                    .build();
                row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
                let (a, f, d) = (Rc::downgrade(&app), fill2.clone(), d.clone());
                row.connect_activated(move |_| {
                    let (Some(app), Some(d)) = (a.upgrade(), d.upgrade()) else {
                        return;
                    };
                    let f = f.clone();
                    network_dialog_then(&app, Some(cfg.clone()), Some(d.upcast()), move || {
                        if let Some(f) = &*f.borrow() {
                            f();
                        }
                    });
                });
                group.add(&row);
                rows.borrow_mut().push(row);
            }
        })
    };
    *fill.borrow_mut() = Some(f.clone());
    f();
    let (a, d) = (Rc::downgrade(app), dlg.downgrade());
    add.connect_clicked(move |_| {
        let (Some(app), Some(d)) = (a.upgrade(), d.upgrade()) else {
            return;
        };
        let f = f.clone();
        network_dialog_then(&app, None, Some(d.upcast()), move || f());
    });
    // the dialog keeps its network list's refresher until it closes (a cycle otherwise)
    dlg.connect_closed(move |_| {
        fill.borrow_mut().take();
    });
    dlg.present(app.window().map(|w| w.win.clone()).as_ref());
}

pub fn host_description(key: &str, time: &str) -> String {
    if key == "litterbox" {
        trf(
            "Litterbox (litterbox.catbox.moe): removed after {t}",
            &[("t", if time.is_empty() { "24h" } else { time })],
        )
    } else {
        tr("catbox.moe: kept until nobody opened it for two years")
    }
}

// ---------------------------------------------------------------- sending files

const MAX_UPLOAD: u64 = 200 * 1024 * 1024;

thread_local! {
    static UPLOADS: RefCell<std::collections::HashMap<u64, Box<dyn FnOnce(UploadResult)>>> = RefCell::default();
    static NEXT_UPLOAD: std::cell::Cell<u64> = const { std::cell::Cell::new(1) };
}

/// The core tells on its own threads: the result goes to the main loop, to the upload's own
/// callback there.
struct Uploaded {
    id: u64,
    to_main: Box<dyn Fn(Box<dyn FnOnce() + Send>) + Send + Sync>,
}

impl UploadListener for Uploaded {
    fn on_upload(&self, result: UploadResult) {
        let id = self.id;
        (self.to_main)(Box::new(move || {
            if let Some(f) = UPLOADS.with(|u| u.borrow_mut().remove(&id)) {
                f(result);
            }
        }));
    }
}

/// Upload a file for buffer: The Lounge's uploader for its networks, else the file host.
/// For testing: upload a file to the current buffer's The Lounge server, without asking, and
/// put the link in the message line. Never to a public host.
pub fn test_upload(w: &Rc<Window>, path: &str) {
    let (Some(app), Some(b)) = (w.app(), w.current()) else {
        return;
    };
    let Ok(data) = std::fs::read(path) else {
        return;
    };
    let name = std::path::Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    // a Matrix room: only on a test server on this machine
    if app.acts_on_messages(b) {
        let hs = app
            .network_of(b)
            .and_then(|n| app.config_id_of(n))
            .and_then(|id| app.settings.network(&id))
            .and_then(|n| {
                n.get("homeserver")
                    .and_then(|v| v.as_str())
                    .map(String::from)
            })
            .unwrap_or_default();
        if !(hs.contains("://127.0.0.1") || hs.contains("://localhost")) {
            eprintln!("upload: {hs} is not a local test server, not uploading");
            return;
        }
        let mime = if name.ends_with(".png") {
            "image/png"
        } else {
            "image/jpeg"
        };
        eprintln!("upload: sending {name} to the room");
        app.send_file(b, &name, mime, data);
        return;
    }
    if app.lounge_uploads(b).is_none() {
        eprintln!("upload: not a The Lounge buffer, not uploading");
        return;
    }
    let w2 = Rc::downgrade(w);
    upload(&app, b, &name, "image/png", data, move |r| {
        eprintln!(
            "upload: {}",
            match &r {
                UploadResult::Done { url } => url.clone(),
                _ => upload_error(&r),
            }
        );
        if let (Some(w), UploadResult::Done { url }) = (w2.upgrade(), &r) {
            w.put_link(b, url);
        }
    });
}

fn upload(
    app: &Rc<App>,
    buffer: u64,
    name: &str,
    ctype: &str,
    data: Vec<u8>,
    done: impl FnOnce(UploadResult) + 'static,
) {
    let id = NEXT_UPLOAD.with(|n| n.replace(n.get() + 1));
    UPLOADS.with(|u| u.borrow_mut().insert(id, Box::new(done)));
    let listener = Arc::new(Uploaded {
        id,
        to_main: Box::new(app.sender()),
    });
    match app.lounge_uploads(buffer) {
        Some(a) => a.upload(name.to_string(), ctype.to_string(), data, listener),
        None => {
            let host = app.settings.str("upload_host");
            let host = if host == "litterbox" {
                host
            } else {
                "catbox".into()
            };
            let mut time = app.settings.str("litterbox_time");
            if time.is_empty() {
                time = "24h".into();
            }
            upload_to_host(
                host,
                time,
                name.to_string(),
                ctype.to_string(),
                data,
                listener,
            );
        }
    }
}

/// The words for an upload that did not work.
fn upload_error(r: &UploadResult) -> String {
    match r {
        UploadResult::Done { .. } => String::new(),
        UploadResult::NotNow => tr("The Lounge does not take uploads right now"),
        UploadResult::TooLarge { max } => {
            tr("The file is larger than The Lounge allows ({mb:.1f} MB)")
                .replace("{mb:.1f}", &format!("{:.1}", *max as f64 / 1048576.0))
        }
        UploadResult::NoAnswer => tr("The Lounge did not answer"),
        UploadResult::Failed { status, message } => {
            if !message.is_empty() {
                message.clone()
            } else if *status > 0 {
                trf(
                    "the server answered {code}",
                    &[("code", &status.to_string())],
                )
            } else {
                tr("the server could not be reached")
            }
        }
    }
}

/// Read each file and offer to upload it, one after the other.
pub fn send_files(w: &Rc<Window>, mut files: Vec<gtk::gio::File>) {
    if files.is_empty() || w.current().is_none() {
        return;
    }
    let f = files.remove(0);
    let w2 = w.clone();
    let rest = move || send_files(&w2, files);
    let info = f.query_info(
        "standard::size,standard::content-type,standard::display-name",
        gtk::gio::FileQueryInfoFlags::NONE,
        gtk::gio::Cancellable::NONE,
    );
    let info = match info {
        Ok(i) => i,
        Err(e) => {
            w.toast(&trf(
                "Cannot read {name}: {e}",
                &[
                    (
                        "name",
                        &f.basename()
                            .map(|b| b.display().to_string())
                            .unwrap_or_default(),
                    ),
                    ("e", e.message()),
                ],
            ));
            rest();
            return;
        }
    };
    if info.size() as u64 > MAX_UPLOAD {
        w.toast(&trf(
            "{name} is too large to send (more than {mb} MB)",
            &[
                ("name", &info.display_name()),
                ("mb", &(MAX_UPLOAD / 1048576).to_string()),
            ],
        ));
        rest();
        return;
    }
    let w3 = w.clone();
    f.load_contents_async(gtk::gio::Cancellable::NONE, move |res| match res {
        Ok((data, _)) => {
            let ctype = info
                .content_type()
                .and_then(|t| gtk::gio::content_type_get_mime_type(&t))
                .map(|m| m.to_string())
                .unwrap_or_else(|| "application/octet-stream".into());
            offer_upload(
                &w3,
                &info.display_name(),
                &ctype,
                data.to_vec(),
                Some(Box::new(rest)),
            );
        }
        Err(e) => {
            w3.toast(&trf(
                "Cannot read {name}: {e}",
                &[("name", &info.display_name()), ("e", e.message())],
            ));
            rest();
        }
    });
}

/// A pasted picture: as a PNG named after the moment.
pub fn send_picture(w: &Rc<Window>, texture: &gdk::Texture) {
    let data = texture.save_to_png_bytes().to_vec();
    let name = glib::DateTime::now_local()
        .ok()
        .and_then(|d| d.format("picture-%Y%m%d-%H%M%S.png").ok())
        .map(|s| s.to_string())
        .unwrap_or_else(|| "picture.png".into());
    offer_upload(w, &name, "image/png", data, None);
}

thread_local! {
    /// Files on their way to a Matrix room: their buffer, name and the toast that says so.
    static SENDING: RefCell<Vec<(u64, String, adw::Toast)>> = const { RefCell::new(Vec::new()) };
}

/// A file sent to a Matrix room arrived (error empty) or did not.
pub fn file_sent(w: &Window, buffer: u64, name: &str, error: &str) {
    let toast = SENDING.with(|s| {
        let mut s = s.borrow_mut();
        let i = s.iter().position(|(b, n, _)| *b == buffer && n == name)?;
        Some(s.remove(i).2)
    });
    if let Some(t) = toast {
        t.dismiss();
    }
    if !error.is_empty() {
        let t = adw::Toast::builder()
            .title(esc(&trf(
                "Sending {name} failed: {e}",
                &[("name", name), ("e", error)],
            )))
            .timeout(8)
            .build();
        w.toasts.add_toast(t);
    }
}

/// Ask first: where the file goes, and who can open it.
pub fn offer_upload(
    w: &Rc<Window>,
    name: &str,
    ctype: &str,
    data: Vec<u8>,
    then: Option<Box<dyn FnOnce()>>,
) {
    let (Some(app), Some(b)) = (w.app(), w.current()) else {
        return;
    };
    // Matrix: the file goes to the room itself, through the account's own server
    let matrix = app.acts_on_messages(b);
    let encrypted = app.bufs.borrow().get(&b).is_some_and(|x| x.info.encrypted);
    let dest = if app.lounge_uploads(b).is_some() {
        tr("your The Lounge server")
    } else if app.settings.str("upload_host") == "litterbox" {
        "Litterbox".into()
    } else {
        "catbox.moe".into()
    };
    let size = glib::format_size(data.len() as u64).to_string();
    let body = if matrix && encrypted {
        trf(
            "{size}. It is sent to the room through your Matrix server, encrypted: only the people in the room can open it.",
            &[("size", &size)],
        )
    } else if matrix {
        trf(
            "{size}. It is sent to the room through your Matrix server. The room is not encrypted: the server and the people in the room can open it.",
            &[("size", &size)],
        )
    } else {
        trf(
            "{size}. It is uploaded to {dest}; anyone with the link can open it. The link is put in your message line, so you can add text before you send it.",
            &[("size", &size), ("dest", &dest)],
        )
    };
    let d = adw::AlertDialog::builder()
        .heading(trf("Send {name}?", &[("name", name)]))
        .body(body)
        .build();
    let extra = gtk::Box::new(gtk::Orientation::Vertical, 12);
    if ctype.starts_with("image/")
        && let Ok(tex) = gdk::Texture::from_bytes(&glib::Bytes::from(&data))
    {
        let pic = gtk::Picture::for_paintable(&tex);
        pic.set_can_shrink(true);
        pic.set_size_request(-1, 180);
        extra.append(&pic);
    }
    // a photo that says where it was taken: take that out, unless asked not to
    let strip = balloon_core::exif::has_location(data.clone()).then(|| {
        let c = gtk::CheckButton::builder()
            .label(tr("Remove the location where the photo was taken"))
            .active(true)
            .halign(gtk::Align::Center)
            .build();
        c.set_tooltip_text(Some(&tr(
            "This photo contains the GPS position where it was taken.",
        )));
        extra.append(&c);
        c
    });
    if extra.first_child().is_some() {
        d.set_extra_child(Some(&extra));
    }
    let send = if matrix { tr("Send") } else { tr("Upload") };
    d.add_responses(&[("cancel", &tr("Cancel")), ("send", &send)]);
    d.set_response_appearance("send", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("send"));
    d.set_close_response("cancel");
    let (w2, name, ctype) = (w.clone(), name.to_string(), ctype.to_string());
    let then = RefCell::new(then);
    let data = RefCell::new(Some(data));
    d.connect_response(None, move |_, resp| {
        if resp == "send"
            && let Some(mut data) = data.borrow_mut().take()
            && let Some(app) = w2.app()
        {
            if strip.as_ref().is_some_and(|c| c.is_active()) {
                data = balloon_core::exif::without_location(data);
            }
            if matrix {
                let file = std::path::Path::new(&name)
                    .file_name()
                    .map_or(name.clone(), |f| f.to_string_lossy().into_owned());
                let busy = adw::Toast::builder()
                    .title(esc(&trf("Sending {name}…", &[("name", &file)])))
                    .timeout(0)
                    .build();
                w2.toasts.add_toast(busy.clone());
                SENDING.with(|s| s.borrow_mut().push((b, file.clone(), busy)));
                app.send_file(b, &file, &ctype, data);
                if let Some(f) = then.borrow_mut().take() {
                    f();
                }
                return;
            }
            let busy = adw::Toast::builder()
                .title(esc(&trf("Uploading {name}…", &[("name", &name)])))
                .timeout(0)
                .build();
            w2.toasts.add_toast(busy.clone());
            let (w3, n) = (Rc::downgrade(&w2), name.clone());
            upload(&app, b, &name, &ctype, data, move |r| {
                busy.dismiss();
                let Some(w) = w3.upgrade() else { return };
                match &r {
                    UploadResult::Done { url } => w.put_link(b, url),
                    _ => {
                        let t = adw::Toast::builder()
                            .title(esc(&trf(
                                "Uploading {name} failed: {e}",
                                &[("name", &n), ("e", &upload_error(&r))],
                            )))
                            .timeout(8)
                            .build();
                        w.toasts.add_toast(t);
                    }
                }
            });
        }
        if let Some(f) = then.borrow_mut().take() {
            f();
        }
    });
    d.present(Some(&w.win));
}
