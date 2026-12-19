//! Sloppy Balloon: IRC as a comic strip, the way Microsoft Comic Chat did it. The GTK app,
//! in Rust, on the shared core (core/).

#![allow(clippy::type_complexity)]

mod app;
mod comic;
mod dialogs;
mod i18n;
mod preview;
mod settings;
mod textview;
mod theme;
mod window;

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};

use crate::i18n::tr;

/// While it is not done, the app has a name of its own: it can run next to the Python app.
pub const APP_ID: &str = "io.github.sebastius.SloppyBalloon.Rust";
/// The icon is the Python app's for now.
const ICON: &str = "io.github.sebastius.SloppyBalloon";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// While it runs next to the Python app, it says it is the Rust one.
pub const NAME: &str = "Sloppy Balloon (Rust)";

fn about(app: &app::App) {
    let d = adw::AboutDialog::builder()
        .application_name("Sloppy Balloon")
        .application_icon(ICON)
        .version(format!("{VERSION} (Rust)"))
        .developer_name("Sloppy Balloon contributors")
        .comments(tr("A modern IRC client for GNOME that can show every channel as a comic strip, in the manner of Microsoft Comic Chat (1996). Also connects to The Lounge."))
        .license_type(gtk::License::MitX11)
        .website("https://github.com/sebastius/SloppyBalloon")
        .build();
    d.add_legal_section(
        "Microsoft Comic Chat",
        Some("Copyright © Microsoft Corporation. Characters © 1996–1998 Microsoft Corporation; the original set by Jim Woodring."),
        gtk::License::MitX11,
        Some("The characters, backgrounds, emotion rules and panel layout come from Microsoft's Comic Chat release (github.com/microsoft/comic-chat). “Microsoft” and “Comic Chat” are trademarks of Microsoft Corporation; this is an independent project."),
    );
    d.add_legal_section(
        "Comic Relief",
        Some("Copyright 2013 The Comic Relief Project Authors"),
        gtk::License::Custom,
        Some("SIL Open Font License 1.1"),
    );
    d.add_legal_section(
        &tr("Hyphenation patterns"),
        Some("Dutch: © 1996 Piet Tutelaers; US English: © 1990, 2004, 2005 Gerard D.C. Kuiken (hyph-utf8)"),
        gtk::License::MitX11,
        None,
    );
    d.present(app.window().map(|w| w.win.clone()).as_ref());
}

fn main() -> glib::ExitCode {
    glib::set_application_name(NAME);
    let gtk = adw::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::empty())
        .build();
    let state: Rc<RefCell<Option<Rc<app::App>>>> = Rc::new(RefCell::new(None));
    let s = state.clone();
    gtk.connect_startup(move |g| {
        gtk::Window::set_default_icon_name(ICON);
        let app = app::App::new(g);
        *s.borrow_mut() = Some(app.clone());
        let add = |name: &str, f: Box<dyn Fn(&Rc<app::App>)>| {
            let a = gio::SimpleAction::new(name, None);
            let w = Rc::downgrade(&app);
            a.connect_activate(move |_, _| {
                if let Some(app) = w.upgrade() {
                    f(&app);
                }
            });
            g.add_action(&a);
        };
        add("preferences", Box::new(dialogs::preferences));
        add(
            "add-network",
            Box::new(|a| dialogs::network_dialog(a, None, None)),
        );
        add("about", Box::new(|a| about(a)));
        add(
            "quit",
            Box::new(|a| {
                for w in a.gtk.windows() {
                    w.close();
                }
                a.gtk.quit();
            }),
        );
        g.set_accels_for_action("app.quit", &["<Control>q"]);
        let show = gio::SimpleAction::new("show-buffer", Some(glib::VariantTy::STRING));
        let w = Rc::downgrade(&app);
        show.connect_activate(move |_, p| {
            if let (Some(app), Some(t)) = (w.upgrade(), p.and_then(|p| p.str().map(String::from))) {
                app.show_by_name(&t);
            }
        });
        g.add_action(&show);
    });
    let s = state.clone();
    gtk.connect_activate(move |_| {
        let Some(app) = s.borrow().clone() else {
            return;
        };
        if app.window().is_none() {
            let w = window::Window::new(&app);
            *app.win.borrow_mut() = Some(w.clone());
            app.start();
            w.buffers_changed();
            window::test_hook(&app);
        }
        if let Some(w) = app.window() {
            w.present();
        }
    });
    let s = state.clone();
    gtk.connect_shutdown(move |_| {
        if let Some(app) = s.borrow().as_ref() {
            app.quit();
        }
    });
    gtk.run()
}
