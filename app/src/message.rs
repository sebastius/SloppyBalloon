//! What to do with a message (Matrix): answer it, in a thread too, react to it, change or
//! delete your own, copy its text, open or save its file. Opened with a right-click (or a long press) on a line of
//! the text view or on a balloon of the comic.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;
use balloon_core::format::strip;
use balloon_core::model::{Line, LineKind};
use gtk::{gdk, gio, glib};

use crate::i18n::{tr, trf};
use crate::window::Window;

thread_local! {
    static OPEN: std::cell::RefCell<Option<glib::WeakRef<gtk::PopoverMenu>>> =
        const { std::cell::RefCell::new(None) };
}

/// The message menu that is open, if one is (for the test snapshot).
pub fn open_menu() -> Option<gtk::PopoverMenu> {
    OPEN.with(|o| o.borrow().as_ref().and_then(|w| w.upgrade()))
        .filter(|p| p.is_visible())
}

/// The reactions offered at once; any other emoji through the chooser.
const QUICK: [&str; 6] = ["👍", "❤️", "😂", "😮", "😢", "🎉"];

/// The menu for line (in buffer), pointing at (x, y) of widget.
pub fn menu(w: &Rc<Window>, widget: &gtk::Widget, x: f64, y: f64, buffer: u64, line: Line) {
    let Some(app) = w.app() else { return };
    if line.msgid.is_empty() || line.deleted || !app.acts_on_messages(buffer) {
        return;
    }
    let said = matches!(
        line.kind,
        LineKind::Privmsg | LineKind::Action | LineKind::Notice
    );
    let mine = line.own && said && !line.deleted;

    let model = gio::Menu::new();
    let reactions = gio::MenuItem::new(None, None);
    reactions.set_attribute_value("custom", Some(&"reactions".to_variant()));
    let top = gio::Menu::new();
    top.append_item(&reactions);
    model.append_section(None, &top);
    let acts = gio::Menu::new();
    acts.append(Some(&tr("Answer")), Some("msg.reply"));
    acts.append(Some(&tr("Answer in a thread")), Some("msg.thread"));
    if mine && line.kind != LineKind::Notice {
        acts.append(Some(&tr("Change")), Some("msg.edit"));
    }
    acts.append(Some(&tr("Copy text")), Some("msg.copy"));
    if line.code == "media" {
        acts.append(Some(&tr("Open")), Some("msg.open"));
        acts.append(Some(&tr("Save…")), Some("msg.save"));
    }
    model.append_section(None, &acts);
    if mine {
        let del = gio::Menu::new();
        del.append(Some(&tr("Delete…")), Some("msg.delete"));
        model.append_section(None, &del);
    } else if said && !line.nick.is_empty() {
        let block = gio::Menu::new();
        let ignored = app.is_ignored(buffer, &line.nick);
        block.append(
            Some(&tr(if ignored { "Stop ignoring" } else { "Ignore" })),
            Some("msg.ignore"),
        );
        block.append(Some(&tr("Report…")), Some("msg.report"));
        model.append_section(None, &block);
    }

    let pop = gtk::PopoverMenu::from_model(Some(&model));
    pop.set_parent(widget);
    pop.set_has_arrow(true);
    pop.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
    pop.connect_closed(|p| {
        // unparent once it is gone, not while a click in it is still being handled
        let p = p.clone();
        glib::idle_add_local_once(move || p.unparent());
    });

    // a row of emoji, those we already used marked; "…" for any other
    let row = gtk::Box::builder()
        .spacing(2)
        .margin_start(4)
        .margin_end(4)
        .build();
    let react = {
        let (w, msgid, pop) = (Rc::downgrade(w), line.msgid.clone(), pop.clone());
        Rc::new(move |key: &str| {
            pop.popdown();
            if let Some(app) = w.upgrade().and_then(|w| w.app()) {
                app.react(buffer, &msgid, key);
            }
        })
    };
    for key in QUICK {
        let b = gtk::Button::builder()
            .label(key)
            .css_classes(["flat", "balloon-reaction"])
            .tooltip_text(key)
            .build();
        if line.reactions.iter().any(|r| r.own && r.key == key) {
            b.add_css_class("balloon-reacted");
        }
        let react = react.clone();
        b.connect_clicked(move |_| react(key));
        row.append(&b);
    }
    let more = gtk::MenuButton::builder()
        .icon_name("view-more-horizontal-symbolic")
        .css_classes(["flat"])
        .tooltip_text(tr("Other reaction"))
        .build();
    let chooser = gtk::EmojiChooser::new();
    {
        let react = react.clone();
        chooser.connect_emoji_picked(move |_, e| react(e));
    }
    more.set_popover(Some(&chooser));
    row.append(&more);
    pop.add_child(&row, "reactions");

    let group = gio::SimpleActionGroup::new();
    let add = |name: &str, f: Box<dyn Fn(&Rc<Window>)>| {
        let a = gio::SimpleAction::new(name, None);
        let w = Rc::downgrade(w);
        a.connect_activate(move |_, _| {
            if let Some(w) = w.upgrade() {
                f(&w);
            }
        });
        group.add_action(&a);
    };
    let l = line.clone();
    add("reply", Box::new(move |w| w.start_reply(buffer, &l)));
    let id = line.msgid.clone();
    add(
        "thread",
        Box::new(move |w| {
            if let Some(app) = w.app() {
                app.open_thread(buffer, &id);
            }
        }),
    );
    let l = line.clone();
    add("edit", Box::new(move |w| w.start_edit(buffer, &l)));
    let text = strip(line.text.clone());
    add("copy", Box::new(move |w| w.win.clipboard().set_text(&text)));
    let l = line.clone();
    add("delete", Box::new(move |w| ask_delete(w, buffer, &l)));
    let l = line.clone();
    add(
        "ignore",
        Box::new(move |w| {
            if let Some(app) = w.app() {
                let on = !app.is_ignored(buffer, &l.nick);
                app.ignore(buffer, &l.nick, on);
            }
        }),
    );
    let l = line.clone();
    add("report", Box::new(move |w| ask_report(w, buffer, &l)));
    let id = line.msgid.clone();
    add(
        "open",
        Box::new(move |w| {
            if let Some(app) = w.app() {
                app.fetch_media(buffer, &id, false);
            }
        }),
    );
    let l = line.clone();
    add("save", Box::new(move |w| save_media(w, buffer, &l)));
    pop.insert_action_group("msg", Some(&group));
    OPEN.with(|o| *o.borrow_mut() = Some(pop.downgrade()));
    pop.popup();
}

thread_local! {
    /// Files being fetched to be saved, not opened: (buffer, msgid) → where.
    static SAVE_TO: RefCell<HashMap<(u64, String), gio::File>> = RefCell::new(HashMap::new());
}

/// Save a message's file: where first, then it is fetched.
pub fn save_media(w: &Rc<Window>, buffer: u64, line: &Line) {
    let d = gtk::FileDialog::builder()
        .title(tr("Save the file"))
        .initial_name(line.text.as_str())
        .build();
    let (ww, msgid) = (Rc::downgrade(w), line.msgid.clone());
    d.save(Some(&w.win), gio::Cancellable::NONE, move |r| {
        let (Ok(f), Some(app)) = (r, ww.upgrade().and_then(|w| w.app())) else {
            return;
        };
        SAVE_TO.with(|s| s.borrow_mut().insert((buffer, msgid.clone()), f));
        app.fetch_media(buffer, &msgid, false);
    });
}

/// A message's file came: saved where the user said, or else opened.
pub fn media_got(
    app: &Rc<crate::app::App>,
    buffer: u64,
    msgid: &str,
    name: &str,
    mime: &str,
    data: Vec<u8>,
    error: &str,
) {
    let toast = |t: String| {
        if let Some(w) = app.window() {
            w.toasts.add_toast(adw::Toast::new(&t));
        }
    };
    let to = SAVE_TO.with(|s| s.borrow_mut().remove(&(buffer, msgid.to_string())));
    if !error.is_empty() {
        toast(trf(
            "Could not get {name}: {e}",
            &[("name", name), ("e", error)],
        ));
        return;
    }
    let file = match to {
        Some(f) => f,
        None => {
            // opened from a folder of our own, by the app that opens such files
            let dir = glib::user_cache_dir().join("sloppy-balloon").join("files");
            let _ = std::fs::create_dir_all(&dir);
            let safe: String = name
                .chars()
                .map(|c| {
                    if c == '/' || c == '\\' || c.is_control() {
                        '_'
                    } else {
                        c
                    }
                })
                .collect();
            let safe = if safe.trim_matches('.').is_empty() {
                "file".to_string()
            } else {
                safe
            };
            gio::File::for_path(dir.join(safe))
        }
    };
    let saved = to_is_save(&file);
    if let Err(e) = file.replace_contents(
        &data,
        None,
        false,
        gio::FileCreateFlags::REPLACE_DESTINATION,
        gio::Cancellable::NONE,
    ) {
        toast(trf(
            "Could not get {name}: {e}",
            &[("name", name), ("e", &e.to_string())],
        ));
        return;
    }
    let _ = mime;
    if saved {
        toast(trf("{name} saved", &[("name", name)]));
    } else {
        let win = app.window();
        gtk::FileLauncher::new(Some(&file)).launch(
            win.as_ref().map(|w| &w.win),
            gio::Cancellable::NONE,
            |_| {},
        );
    }
}

/// Whether a file is one the user chose (not one in our own folder of opened files).
fn to_is_save(f: &gio::File) -> bool {
    let ours = glib::user_cache_dir().join("sloppy-balloon").join("files");
    !f.path().is_some_and(|p| p.starts_with(&ours))
}

/// Report a message to the administrators of the user's server: why (they read it), and
/// whether to ignore its writer too.
pub fn ask_report(w: &Rc<Window>, buffer: u64, line: &Line) {
    let d = adw::AlertDialog::new(
        Some(&tr("Report this message?")),
        Some(&tr(
            "The administrators of your server get the message and your reason. \
             The writer is not told who reported it.",
        )),
    );
    let quote = gtk::Label::builder()
        .label(format!(
            "{}: {}",
            line.nick,
            strip(line.text.clone())
                .chars()
                .take(200)
                .collect::<String>()
        ))
        .wrap(true)
        .xalign(0.0)
        .css_classes(["dim-label"])
        .build();
    let reason = gtk::Entry::builder()
        .placeholder_text(tr("Reason (for example: spam, abuse)"))
        .activates_default(true)
        .build();
    let also = gtk::CheckButton::with_label(&tr("Also ignore this person"));
    also.set_active(true);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
    body.append(&quote);
    body.append(&reason);
    body.append(&also);
    d.set_extra_child(Some(&body));
    d.add_responses(&[("cancel", &tr("Cancel")), ("report", &tr("Report"))]);
    d.set_response_appearance("report", adw::ResponseAppearance::Destructive);
    d.set_default_response(Some("report"));
    d.set_close_response("cancel");
    let (ww, msgid, nick) = (Rc::downgrade(w), line.msgid.clone(), line.nick.clone());
    d.connect_response(None, move |_, r| {
        if r == "report"
            && let Some(app) = ww.upgrade().and_then(|w| w.app())
        {
            app.report(buffer, &msgid, &reason.text());
            if also.is_active() && !app.is_ignored(buffer, &nick) {
                app.ignore(buffer, &nick, true);
            }
        }
    });
    d.present(Some(&w.win));
}

/// Deleting is for everyone, so first a question.
fn ask_delete(w: &Rc<Window>, buffer: u64, line: &Line) {
    let d = adw::AlertDialog::new(
        Some(&tr("Delete this message?")),
        Some(&tr("It is deleted for everyone in the room.")),
    );
    let quote = gtk::Label::builder()
        .label(
            strip(line.text.clone())
                .chars()
                .take(200)
                .collect::<String>(),
        )
        .wrap(true)
        .css_classes(["dim-label"])
        .build();
    d.set_extra_child(Some(&quote));
    d.add_responses(&[("cancel", &tr("Cancel")), ("delete", &tr("Delete"))]);
    d.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
    d.set_default_response(Some("cancel"));
    d.set_close_response("cancel");
    let (ww, msgid) = (Rc::downgrade(w), line.msgid.clone());
    d.connect_response(None, move |_, r| {
        if r == "delete"
            && let Some(app) = ww.upgrade().and_then(|w| w.app())
        {
            app.delete(buffer, &msgid);
        }
    });
    d.present(Some(&w.win));
}

/// Right-click or long press on widget: hit(x, y) says which line is there, if any.
pub fn attach(
    widget: &gtk::Widget,
    window: impl Fn() -> Option<Rc<Window>> + 'static,
    hit: impl Fn(f64, f64) -> Option<(u64, Line)> + 'static,
) {
    let open = Rc::new(move |g: &gtk::Gesture, x: f64, y: f64| {
        let (Some(w), Some((buffer, line))) = (window(), hit(x, y)) else {
            return;
        };
        g.set_state(gtk::EventSequenceState::Claimed);
        if let Some(widget) = g.widget() {
            menu(&w, &widget, x, y, buffer, line);
        }
    });
    let right = gtk::GestureClick::builder().button(3).build();
    // before the text view's own menu
    right.set_propagation_phase(gtk::PropagationPhase::Capture);
    let o = open.clone();
    right.connect_pressed(move |g, _, x, y| o(g.upcast_ref(), x, y));
    widget.add_controller(right);
    let long = gtk::GestureLongPress::new();
    long.set_touch_only(true);
    long.connect_pressed(move |g, x, y| open(g.upcast_ref(), x, y));
    widget.add_controller(long);
}
