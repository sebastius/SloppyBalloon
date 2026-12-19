//! Sloppy Balloon: IRC as a comic strip, the way Microsoft Comic Chat did it. The GTK app,
//! in Rust, on the shared core (core/).

mod app;
mod i18n;
mod settings;
mod textview;
mod theme;
mod window;

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};

/// While it is not done, the app has a name of its own: it can run next to the Python app.
pub const APP_ID: &str = "io.github.sebastius.SloppyBalloon.Rust";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() -> glib::ExitCode {
    let gtk = adw::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::empty())
        .build();
    let state: Rc<RefCell<Option<Rc<app::App>>>> = Rc::new(RefCell::new(None));
    let s = state.clone();
    gtk.connect_activate(move |g| {
        let app = s
            .borrow_mut()
            .get_or_insert_with(|| app::App::new(g))
            .clone();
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
    gtk.connect_startup(move |g| {
        let quit = gio::SimpleAction::new("quit", None);
        let gg = g.clone();
        quit.connect_activate(move |_, _| {
            for w in gg.windows() {
                w.close();
            }
            gg.quit();
        });
        g.add_action(&quit);
        g.set_accels_for_action("app.quit", &["<Control>q"]);
        let about = gio::SimpleAction::new("about", None);
        let gg = g.clone();
        about.connect_activate(move |_, _| {
            let dlg = adw::AboutDialog::builder()
                .application_name("Sloppy Balloon")
                .version(VERSION)
                .developer_name("sebastius")
                .license_type(gtk::License::MitX11)
                .website("https://sebastius.github.io/SloppyBalloon/")
                .issue_url("https://github.com/sebastius/SloppyBalloon/issues")
                .build();
            dlg.present(gg.active_window().as_ref());
        });
        g.add_action(&about);
        let _ = &s;
    });
    let s = state.clone();
    gtk.connect_shutdown(move |_| {
        if let Some(app) = s.borrow().as_ref() {
            app.quit();
        }
    });
    gtk.run()
}
