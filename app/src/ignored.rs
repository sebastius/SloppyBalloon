//! Who the user ignores on a network (IRC: masks; Matrix: user ids): the list, to take
//! people off and to add someone.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;

use crate::app::App;
use crate::i18n::tr;

thread_local! {
    /// The list that is open: its network, and how to fill it again.
    static OPEN: RefCell<Option<(u64, Rc<dyn Fn()>)>> = const { RefCell::new(None) };
}

/// Who network ignores changed: the open list shows it.
pub fn changed(network: u64) {
    let f = OPEN.with(|o| {
        o.borrow()
            .as_ref()
            .filter(|(n, _)| *n == network)
            .map(|(_, f)| f.clone())
    });
    if let Some(f) = f {
        f();
    }
}

pub fn dialog(app: &Rc<App>, network: u64) {
    let (Some(w), Some(server)) = (app.window(), app.server_of(network)) else {
        return;
    };
    let matrix = app.is_matrix(network);
    let page = adw::PreferencesPage::new();
    let add = adw::PreferencesGroup::builder()
        .description(tr(if matrix {
            "Your server sends nothing more of theirs, on all your devices: no messages, no invitations. What they said before is hidden too."
        } else {
            "What they say, their notices and their invitations do not come in, and what they said before is hidden. A mask like nick!user@host may have * and ?."
        }))
        .build();
    let entry = adw::EntryRow::builder()
        .title(tr(if matrix {
            "Ignore someone (@name:server)"
        } else {
            "Ignore someone (nick or mask)"
        }))
        .show_apply_button(true)
        .build();
    add.add(&entry);
    page.add(&add);
    let list = adw::PreferencesGroup::builder()
        .title(tr("Ignored"))
        .build();
    page.add(&list);

    let rows: Rc<RefCell<Vec<gtk::Widget>>> = Rc::default();
    let fill: Rc<dyn Fn()> = {
        let (app, list, rows) = (Rc::downgrade(app), list.clone(), rows.clone());
        Rc::new(move || {
            let Some(app) = app.upgrade() else { return };
            for r in rows.borrow_mut().drain(..) {
                list.remove(&r);
            }
            let who = app.ignored_list(network);
            if who.is_empty() {
                let r = adw::ActionRow::builder()
                    .title(tr("Nobody is ignored"))
                    .css_classes(["dim-label"])
                    .build();
                list.add(&r);
                rows.borrow_mut().push(r.upcast());
            }
            for name in who {
                let r = adw::ActionRow::builder().title(glib_escape(&name)).build();
                let b = gtk::Button::builder()
                    .icon_name("user-trash-symbolic")
                    .tooltip_text(tr("Stop ignoring"))
                    .valign(gtk::Align::Center)
                    .css_classes(["flat"])
                    .build();
                let a = Rc::downgrade(&app);
                b.connect_clicked(move |_| {
                    if let Some(a) = a.upgrade() {
                        a.ignore(server, &name, false);
                    }
                });
                r.add_suffix(&b);
                list.add(&r);
                rows.borrow_mut().push(r.upcast());
            }
        })
    };
    fill();
    {
        let a = Rc::downgrade(app);
        entry.connect_apply(move |e| {
            let who = e.text().trim().to_string();
            if let (Some(a), false) = (a.upgrade(), who.is_empty()) {
                a.ignore(server, &who, true);
                e.set_text("");
            }
        });
    }
    OPEN.with(|o| *o.borrow_mut() = Some((network, fill)));

    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&page));
    let d = adw::Dialog::builder()
        .title(tr("Ignored people"))
        .content_width(460)
        .content_height(520)
        .child(&view)
        .build();
    d.connect_closed(|_| OPEN.with(|o| *o.borrow_mut() = None));
    d.present(Some(&w.win));
}

fn glib_escape(s: &str) -> String {
    gtk::glib::markup_escape_text(s).to_string()
}
