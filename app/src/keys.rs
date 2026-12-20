//! A Matrix account's keys, in dialogs: recovery (setting it up, the key to write down,
//! entering it on a new device) and verifying this device with another one by emojis.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use adw::prelude::*;
use balloon_core::matrix::MatrixAccount;
use gtk::glib;

use crate::app::{App, Backend};
use crate::i18n::{tr, trf};

/// How an account's keys are: recovery ("enabled", "disabled", "incomplete", "unknown"), and
/// whether this device is verified.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Security {
    pub recovery: String,
    pub verified: bool,
}

thread_local! {
    /// the verification shown: its flow and dialog
    static SHOWN: RefCell<Option<(String, adw::AlertDialog)>> = const { RefCell::new(None) };
}

fn account(app: &App, id: &str) -> Option<Arc<MatrixAccount>> {
    match app.backends.borrow().get(id) {
        Some(Backend::Matrix(a)) => Some(a.clone()),
        _ => None,
    }
}

fn name_of(app: &App, id: &str) -> String {
    app.settings
        .network(id)
        .and_then(|n| n.get("name").and_then(|v| v.as_str()).map(str::to_string))
        .unwrap_or_else(|| "Matrix".into())
}

/// The keys changed. On a device without the keys (recovery set up elsewhere), ask once
/// how to get them.
pub fn security_changed(app: &Rc<App>, id: &str, s: Security) {
    let old = app.security.borrow_mut().insert(id.to_string(), s.clone());
    if old.as_ref() == Some(&s) {
        return;
    }
    if s.recovery == "incomplete" && !s.verified && app.asked_keys.borrow_mut().insert(id.into()) {
        let (app, id) = (app.clone(), id.to_string());
        glib::idle_add_local_once(move || unlock(&app, &id));
    }
}

/// Ask how to unlock the encrypted history: the recovery key, or another device.
pub fn unlock(app: &Rc<App>, id: &str) {
    let Some(w) = app.window() else { return };
    let d = adw::AlertDialog::builder()
        .heading(tr("Unlock your encrypted messages"))
        .body(trf(
            "To read encrypted messages on {name} here too, enter your recovery key or verify this device with one where you are logged in already.",
            &[("name", &name_of(app, id))],
        ))
        .build();
    d.add_responses(&[
        ("later", &tr("Later")),
        ("verify", &tr("Use another device")),
        ("key", &tr("Enter recovery key")),
    ]);
    d.set_response_appearance("key", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("key"));
    d.set_close_response("later");
    let (app2, id2) = (app.clone(), id.to_string());
    d.connect_response(None, move |_, r| match r {
        "key" => enter_key(&app2, &id2),
        "verify" => {
            if let Some(a) = account(&app2, &id2) {
                a.verify_self();
            }
        }
        _ => {}
    });
    d.present(Some(&w.win));
}

/// Ask for the recovery key.
pub fn enter_key(app: &Rc<App>, id: &str) {
    let Some(w) = app.window() else { return };
    let entry = gtk::PasswordEntry::builder()
        .show_peek_icon(true)
        .activates_default(true)
        .build();
    let d = adw::AlertDialog::builder()
        .heading(tr("Enter recovery key"))
        .body(tr(
            "The recovery key you wrote down when you set up recovery (also called security key).",
        ))
        .extra_child(&entry)
        .build();
    d.add_responses(&[("cancel", &tr("Cancel")), ("ok", &tr("Unlock"))]);
    d.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("ok"));
    d.set_close_response("cancel");
    let (app2, id2) = (app.clone(), id.to_string());
    d.connect_response(None, move |_, r| {
        if r == "ok"
            && let Some(a) = account(&app2, &id2)
        {
            a.recover(entry.text().to_string());
        }
    });
    d.present(Some(&w.win));
}

/// Recovery was set up: show the key to keep.
pub fn show_key(app: &Rc<App>, key: &str) {
    let Some(w) = app.window() else { return };
    let label = gtk::Label::builder()
        .label(key)
        .selectable(true)
        .wrap(true)
        .css_classes(["monospace", "title-4"])
        .build();
    let d = adw::AlertDialog::builder()
        .heading(tr("Your recovery key"))
        .body(tr(
            "Keep it somewhere safe, such as a password manager. With it you can read your encrypted messages on a new device; without it, and without another device, they are lost.",
        ))
        .extra_child(&label)
        .build();
    d.add_responses(&[("copy", &tr("Copy")), ("ok", &tr("I have kept it"))]);
    d.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    d.set_close_response("ok");
    let k = key.to_string();
    let win = w.win.clone();
    d.connect_response(None, move |_, r| {
        if r == "copy" {
            win.clipboard().set_text(&k);
        }
    });
    d.present(Some(&w.win));
}

/// The account's keys: how they are, and what can be done.
pub fn keys_dialog(app: &Rc<App>, id: &str) {
    let Some(w) = app.window() else { return };
    let s = app.security.borrow().get(id).cloned().unwrap_or_default();
    let recovery = match s.recovery.as_str() {
        "enabled" => tr("Recovery is set up: your encrypted messages are backed up."),
        "incomplete" => tr("Recovery is set up, but this device does not have the keys yet."),
        "disabled" => tr("Recovery is not set up: encrypted messages are only on your devices."),
        _ => tr("The state of your keys is not known yet."),
    };
    let device = if s.verified {
        tr("This device is verified.")
    } else {
        tr("This device is not verified.")
    };
    let d = adw::AlertDialog::builder()
        .heading(trf("Encryption on {name}", &[("name", &name_of(app, id))]))
        .body(format!("{recovery}\n{device}"))
        .build();
    d.add_response("close", &tr("Close"));
    if s.recovery == "disabled" {
        d.add_response("enable", &tr("Set up recovery"));
        d.set_response_appearance("enable", adw::ResponseAppearance::Suggested);
    }
    if s.recovery == "incomplete" || (s.recovery == "enabled" && !s.verified) {
        d.add_response("key", &tr("Enter recovery key"));
    }
    if !s.verified {
        d.add_response("verify", &tr("Use another device"));
    }
    d.set_close_response("close");
    let (app2, id2) = (app.clone(), id.to_string());
    d.connect_response(None, move |_, r| {
        let Some(a) = account(&app2, &id2) else {
            return;
        };
        match r {
            "enable" => a.enable_recovery(),
            "key" => enter_key(&app2, &id2),
            "verify" => a.verify_self(),
            _ => {}
        }
    });
    d.present(Some(&w.win));
}

fn close_shown(flow: Option<&str>) {
    SHOWN.with(|s| {
        let mut s = s.borrow_mut();
        if flow.is_none_or(|f| s.as_ref().is_some_and(|(sf, _)| sf == f))
            && let Some((_, d)) = s.take()
        {
            d.force_close();
        }
    });
}

/// A step in verifying a device: one dialog at a time, following the steps.
#[allow(clippy::too_many_arguments)]
pub fn verification(
    app: &Rc<App>,
    id: &str,
    flow: &str,
    user: &str,
    device: &str,
    state: &str,
    emojis: &[String],
    reason: &str,
) {
    let Some(w) = app.window() else { return };
    close_shown(None);
    let toast = |t: String| w.toasts.add_toast(adw::Toast::new(&t));
    let d = match state {
        "done" => {
            toast(tr("The device is verified"));
            return;
        }
        "cancelled" => {
            let why = match reason {
                "no-identity" => tr(
                    "There is no other device to verify with yet: log in elsewhere first, or set up recovery.",
                ),
                "" => String::new(),
                r => r.to_string(),
            };
            toast(if why.is_empty() {
                tr("Verification stopped")
            } else {
                trf("Verification stopped: {why}", &[("why", &why)])
            });
            return;
        }
        "requested" => {
            let d = adw::AlertDialog::builder()
                .heading(tr("Verify a device?"))
                .body(if device.is_empty() {
                    trf("{user} wants to verify.", &[("user", user)])
                } else {
                    trf(
                        "“{device}” of {user} wants to verify with this device.",
                        &[("device", device), ("user", user)],
                    )
                })
                .build();
            d.add_responses(&[("cancel", &tr("Not now")), ("accept", &tr("Verify"))]);
            d.set_response_appearance("accept", adw::ResponseAppearance::Suggested);
            d
        }
        "emojis" => {
            let grid = gtk::FlowBox::builder()
                .selection_mode(gtk::SelectionMode::None)
                .homogeneous(true)
                .max_children_per_line(4)
                .min_children_per_line(4)
                .build();
            for e in emojis {
                let (sym, name) = e.split_once(' ').unwrap_or((e, ""));
                let b = gtk::Box::new(gtk::Orientation::Vertical, 2);
                let s = gtk::Label::new(Some(sym));
                s.add_css_class("title-1");
                b.append(&s);
                let n = gtk::Label::new(Some(name));
                n.add_css_class("caption");
                b.append(&n);
                grid.insert(&b, -1);
            }
            let d = adw::AlertDialog::builder()
                .heading(tr("Compare the emojis"))
                .body(tr(
                    "Do the same emojis show on the other device, in the same order?",
                ))
                .extra_child(&grid)
                .build();
            d.add_responses(&[
                ("mismatch", &tr("They differ")),
                ("confirm", &tr("They match")),
            ]);
            d.set_response_appearance("mismatch", adw::ResponseAppearance::Destructive);
            d.set_response_appearance("confirm", adw::ResponseAppearance::Suggested);
            d
        }
        _ => {
            let d = adw::AlertDialog::builder()
                .heading(tr("Verifying"))
                .body(tr("Waiting for the other device…"))
                .build();
            d.add_response("cancel", &tr("Cancel"));
            d
        }
    };
    d.set_close_response("cancel");
    let (app2, id2, f) = (app.clone(), id.to_string(), flow.to_string());
    d.connect_response(None, move |dlg, r| {
        // a dialog closed because the next step replaced it answers nothing
        let ours = SHOWN.with(|s| {
            let mut s = s.borrow_mut();
            let ours = s.as_ref().is_some_and(|(_, sd)| sd == dlg);
            if ours {
                s.take();
            }
            ours
        });
        if !ours {
            return;
        }
        let Some(a) = account(&app2, &id2) else {
            return;
        };
        match r {
            "accept" => a.verify_accept(f.clone()),
            "confirm" => a.verify_confirm(f.clone()),
            "mismatch" => a.verify_mismatch(f.clone()),
            _ => a.verify_cancel(f.clone()),
        }
    });
    d.present(Some(&w.win));
    SHOWN.with(|s| *s.borrow_mut() = Some((flow.to_string(), d)));
}
