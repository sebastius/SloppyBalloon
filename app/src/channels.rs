//! An IRC network's channels (LIST), to search and join; or a channel typed in by name.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use balloon_core::model::ChannelInfo;
use gtk::glib;

use crate::app::{App, Backend};
use crate::i18n::{tr, trf};

/// The most rows shown at once: search to see others.
const SHOWN: usize = 200;

thread_local! {
    /// The dialog that is open: its network, and what to do with the list when it comes.
    static OPEN: RefCell<Option<(u64, Rc<dyn Fn(Vec<ChannelInfo>)>)>> =
        const { RefCell::new(None) };
}

/// network's channel list came: shown in the dialog if it is still open.
pub fn came(network: u64, channels: Vec<ChannelInfo>) {
    let f = OPEN.with(|o| {
        o.borrow()
            .as_ref()
            .filter(|(n, _)| *n == network)
            .map(|(_, f)| f.clone())
    });
    if let Some(f) = f {
        f(channels);
    }
}

pub fn dialog(app: &Rc<App>, network: u64) {
    let (Some(w), Some(server)) = (app.window(), app.server_of(network)) else {
        return;
    };
    let irc = app
        .config_id_of(network)
        .and_then(|id| match app.backends.borrow().get(&id) {
            Some(Backend::Irc(n)) => Some(n.clone()),
            _ => None,
        });
    let d = adw::Dialog::builder()
        .title(tr("Join a channel"))
        .content_width(520)
        .content_height(560)
        .build();
    let search = gtk::SearchEntry::builder()
        .placeholder_text(trf(
            "Search, or type a channel on {net}",
            &[("net", &app.net_name(network))],
        ))
        .hexpand(true)
        .margin_start(12)
        .margin_end(12)
        .margin_top(6)
        .margin_bottom(6)
        .build();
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
        .title(tr("Getting the channel list…"))
        .vexpand(true)
        .build();
    let more = gtk::Label::builder()
        .css_classes(["dim-label", "caption"])
        .margin_bottom(12)
        .visible(false)
        .build();
    let stack = gtk::Stack::new();
    stack.add_named(&status, Some("status"));
    let inner = gtk::Box::new(gtk::Orientation::Vertical, 0);
    inner.append(&list);
    inner.append(&more);
    stack.add_named(
        &gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&inner)
            .build(),
        Some("list"),
    );
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.append(&search);
    body.append(&stack);
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&adw::HeaderBar::new());
    tv.set_content(Some(&body));
    d.set_child(Some(&tv));

    let join: Rc<dyn Fn(&str)> = {
        let (a, d) = (Rc::downgrade(app), d.clone());
        Rc::new(move |name: &str| {
            if let Some(a) = a.upgrade() {
                a.send_input(server, &format!("/join {name}"));
            }
            d.close();
        })
    };
    let all: Rc<RefCell<Option<Vec<ChannelInfo>>>> = Rc::default();
    let fill: Rc<dyn Fn()> = {
        let (list, stack, status, search, more, all, join) = (
            list.clone(),
            stack.clone(),
            status.clone(),
            search.clone(),
            more.clone(),
            all.clone(),
            join.clone(),
        );
        Rc::new(move || {
            let all = all.borrow();
            let Some(all) = all.as_ref() else { return };
            while let Some(r) = list.first_child() {
                list.remove(&r);
            }
            let q = search.text().trim().trim_start_matches('#').to_lowercase();
            let hits: Vec<&ChannelInfo> = all
                .iter()
                .filter(|c| {
                    q.is_empty()
                        || c.name.to_lowercase().contains(&q)
                        || c.topic.to_lowercase().contains(&q)
                })
                .collect();
            if hits.is_empty() {
                status.set_icon_name(Some("system-search-symbolic"));
                status.set_title(&tr("No channels found"));
                status.set_description(Some(&tr("Press Enter to join the channel you typed")));
                stack.set_visible_child_name("status");
                return;
            }
            for c in hits.iter().take(SHOWN) {
                let row = adw::ActionRow::builder()
                    .title(glib::markup_escape_text(&c.name))
                    .subtitle(glib::markup_escape_text(&c.topic))
                    .subtitle_lines(2)
                    .build();
                row.add_suffix(
                    &gtk::Label::builder()
                        .label(c.users.to_string())
                        .tooltip_text(tr("People in the channel"))
                        .css_classes(["dim-label", "numeric"])
                        .build(),
                );
                let b = gtk::Button::builder()
                    .label(tr("Join"))
                    .valign(gtk::Align::Center)
                    .css_classes(["suggested-action"])
                    .build();
                let (join, name) = (join.clone(), c.name.clone());
                b.connect_clicked(move |_| join(&name));
                row.add_suffix(&b);
                list.append(&row);
            }
            more.set_visible(hits.len() > SHOWN);
            more.set_label(&trf(
                "{n} more: search to find them",
                &[("n", &(hits.len().saturating_sub(SHOWN)).to_string())],
            ));
            stack.set_visible_child_name("list");
        })
    };
    {
        let fill = fill.clone();
        search.connect_search_changed(move |_| fill());
    }
    {
        let join = join.clone();
        search.connect_activate(move |s| {
            let t = s.text().trim().to_string();
            if !t.is_empty() {
                let t = if t.starts_with(['#', '&', '+', '!']) {
                    t
                } else {
                    format!("#{t}")
                };
                join(&t);
            }
        });
    }
    let got: Rc<dyn Fn(Vec<ChannelInfo>)> = {
        let (all, fill) = (all.clone(), fill.clone());
        Rc::new(move |channels| {
            *all.borrow_mut() = Some(channels);
            fill();
        })
    };
    OPEN.with(|o| *o.borrow_mut() = Some((network, got)));
    d.connect_closed(|_| OPEN.with(|o| *o.borrow_mut() = None));
    match irc {
        Some(n) if app.is_connected(network) => n.request_channels(),
        _ => {
            status.set_icon_name(Some("network-offline-symbolic"));
            status.set_title(&tr("Not connected"));
            status.set_description(Some(&tr("Press Enter to join the channel you typed")));
        }
    }
    d.present(Some(&w.win));
    search.grab_focus();
}
