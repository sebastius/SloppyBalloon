//! Matrix rooms to join or make: the room directory (of your own server, or another), a
//! room by its address, and a new room.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use adw::prelude::*;
use balloon_core::matrix::{MatrixAccount, PublicRoom};
use gtk::glib;

use crate::app::{App, Backend};
use crate::i18n::tr;

thread_local! {
    /// The directory dialog that is open: the account it searches, and what to do with
    /// what is found.
    static OPEN: RefCell<Option<(String, Rc<dyn Fn(&str, &[PublicRoom], &str)>)>> =
        const { RefCell::new(None) };
}

fn account(app: &App, id: &str) -> Option<Arc<MatrixAccount>> {
    match app.backends.borrow().get(id) {
        Some(Backend::Matrix(a)) => Some(a.clone()),
        _ => None,
    }
}

/// The account id found rooms: shown in the directory dialog if it is still open.
pub fn found(id: &str, search: &str, rooms: &[PublicRoom], error: &str) {
    let f = OPEN.with(|o| {
        o.borrow()
            .as_ref()
            .filter(|(i, _)| i == id)
            .map(|(_, f)| f.clone())
    });
    if let Some(f) = f {
        f(search, rooms, error);
    }
}

/// Find a room to join: search the directory, or type an address.
pub fn find_dialog(app: &Rc<App>, id: &str) {
    let (Some(w), Some(acc)) = (app.window(), account(app, id)) else {
        return;
    };
    let d = adw::Dialog::builder()
        .title(tr("Find a room"))
        .content_width(520)
        .content_height(560)
        .build();
    let header = adw::HeaderBar::new();
    let new = gtk::Button::builder()
        .icon_name("list-add-symbolic")
        .tooltip_text(tr("New room…"))
        .build();
    header.pack_start(&new);
    let search = gtk::SearchEntry::builder()
        .placeholder_text(tr("Name, topic, or an address like #room:server"))
        .hexpand(true)
        .build();
    let server = gtk::Entry::builder()
        .placeholder_text(tr("Your server"))
        .tooltip_text(tr(
            "The server whose room directory to search, e.g. matrix.org",
        ))
        .width_chars(14)
        .build();
    let bar = gtk::Box::builder()
        .spacing(6)
        .margin_start(12)
        .margin_end(12)
        .margin_top(6)
        .margin_bottom(6)
        .build();
    bar.append(&search);
    bar.append(&server);
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .margin_start(12)
        .margin_end(12)
        .margin_bottom(12)
        .valign(gtk::Align::Start)
        .build();
    let status = adw::StatusPage::builder()
        .icon_name("system-search-symbolic")
        .title(tr("Searching…"))
        .vexpand(true)
        .build();
    let stack = gtk::Stack::new();
    stack.add_named(&status, Some("status"));
    stack.add_named(
        &gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&list)
            .build(),
        Some("list"),
    );
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.append(&bar);
    body.append(&stack);
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&header);
    tv.set_content(Some(&body));
    d.set_child(Some(&tv));

    // join: the dialog closes, the room opens once joined
    let join: Rc<dyn Fn(&str)> = {
        let (acc, d) = (acc.clone(), d.clone());
        Rc::new(move |address: &str| {
            acc.join_room(address.to_string());
            d.close();
        })
    };
    let row_for = {
        let join = join.clone();
        move |name: &str, sub: &str, members: Option<u64>, address: &str| {
            let row = adw::ActionRow::builder()
                .title(glib::markup_escape_text(name))
                .subtitle(glib::markup_escape_text(sub))
                .subtitle_lines(2)
                .build();
            if let Some(n) = members {
                let l = gtk::Label::builder()
                    .label(n.to_string())
                    .tooltip_text(tr("People in the room"))
                    .css_classes(["dim-label", "numeric"])
                    .build();
                row.add_suffix(&l);
            }
            let b = gtk::Button::builder()
                .label(tr("Join"))
                .valign(gtk::Align::Center)
                .css_classes(["suggested-action"])
                .build();
            let (join, a) = (join.clone(), address.to_string());
            b.connect_clicked(move |_| join(&a));
            row.add_suffix(&b);
            row
        }
    };
    let show: Rc<dyn Fn(&str, &[PublicRoom], &str)> = {
        let (list, stack, status, search, row_for) = (
            list.clone(),
            stack.clone(),
            status.clone(),
            search.clone(),
            Rc::new(row_for),
        );
        Rc::new(move |asked: &str, rooms: &[PublicRoom], error: &str| {
            let typed = search.text().trim().to_string();
            if asked != typed {
                return; // an older search
            }
            list.remove_all();
            // an address typed: that room, first
            if typed.starts_with('#') || typed.starts_with('!') {
                list.append(&row_for(&typed, &tr("Join by its address"), None, &typed));
            }
            for r in rooms {
                let sub = if r.topic.is_empty() {
                    r.address.clone()
                } else {
                    format!("{} · {}", r.address, r.topic)
                };
                list.append(&row_for(&r.name, &sub, Some(r.members), &r.address));
            }
            if list.first_child().is_some() {
                stack.set_visible_child_name("list");
            } else {
                status.set_icon_name(Some("system-search-symbolic"));
                if error.is_empty() {
                    status.set_title(&tr("No rooms found"));
                    status.set_description(Some(&tr(
                        "Try other words, or the directory of another server.",
                    )));
                } else {
                    status.set_title(&tr("The directory could not be searched"));
                    status.set_description(Some(error));
                }
                stack.set_visible_child_name("status");
            }
        })
    };
    OPEN.with(|o| *o.borrow_mut() = Some((id.to_string(), show.clone())));
    d.connect_closed(|_| OPEN.with(|o| *o.borrow_mut() = None));

    let ask = {
        let (acc, search, server, status, stack) = (
            acc.clone(),
            search.clone(),
            server.clone(),
            status.clone(),
            stack.clone(),
        );
        move || {
            status.set_title(&tr("Searching…"));
            status.set_description(None);
            stack.set_visible_child_name("status");
            acc.find_rooms(
                search.text().trim().to_string(),
                server.text().trim().to_string(),
            );
        }
    };
    let ask = Rc::new(ask);
    let a = ask.clone();
    search.connect_search_changed(move |_| a());
    let a = ask.clone();
    server.connect_activate(move |_| a());
    // Enter on an address joins it at once
    let j = join.clone();
    search.connect_activate(move |s| {
        let t = s.text().trim().to_string();
        if t.starts_with('#') || t.starts_with('!') {
            j(&t);
        }
    });
    let (app2, id2, d2) = (app.clone(), id.to_string(), d.clone());
    new.connect_clicked(move |_| {
        d2.close();
        new_room_dialog(&app2, &id2);
    });
    d.present(Some(&w.win));
    ask();
}

/// Make a room: its name and topic, who may join, encrypted or not.
pub fn new_room_dialog(app: &Rc<App>, id: &str) {
    let (Some(w), Some(acc)) = (app.window(), account(app, id)) else {
        return;
    };
    let d = adw::AlertDialog::new(Some(&tr("New room")), None);
    let group = adw::PreferencesGroup::new();
    let name = adw::EntryRow::builder().title(tr("Name")).build();
    let topic = adw::EntryRow::builder().title(tr("Topic")).build();
    let public = adw::SwitchRow::builder()
        .title(tr("Public"))
        .subtitle(tr(
            "In the room directory, and anyone can join. Otherwise by invitation only.",
        ))
        .build();
    let encrypted = adw::SwitchRow::builder()
        .title(tr("Encrypted"))
        .subtitle(tr(
            "Only the people in the room can read it. This cannot be turned off later.",
        ))
        .active(true)
        .build();
    // a public room is mostly unencrypted: anyone can join and read along anyway
    let e = encrypted.clone();
    public.connect_active_notify(move |p| e.set_active(!p.is_active()));
    group.add(&name);
    group.add(&topic);
    group.add(&public);
    group.add(&encrypted);
    d.set_extra_child(Some(&group));
    d.add_responses(&[("cancel", &tr("Cancel")), ("create", &tr("Create"))]);
    d.set_response_appearance("create", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("create"));
    d.set_close_response("cancel");
    d.set_response_enabled("create", false);
    let d2 = d.clone();
    name.connect_changed(move |n| d2.set_response_enabled("create", !n.text().trim().is_empty()));
    d.connect_response(None, move |_, r| {
        if r == "create" {
            acc.create_room(
                name.text().trim().to_string(),
                topic.text().trim().to_string(),
                public.is_active(),
                encrypted.is_active(),
            );
        }
    });
    d.present(Some(&w.win));
}
