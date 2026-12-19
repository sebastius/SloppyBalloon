//! A buffer as text: time, nick and message, with the colours and formatting of IRC, links,
//! a line per day, and wrapped lines that start where the message starts.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::LazyLock;

use balloon_core::format::{Style, format_spans, strip};
use balloon_core::model::{Line, LineKind};
use balloon_core::words::line_words;
use gtk::prelude::*;
use gtk::{glib, pango};
use regex::Regex;

use crate::app::App;
use crate::i18n::{day_label, language};
use crate::theme::{TextTheme, text_theme};

static URL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)\b((?:https?|ftp|ircs?|gemini)://[^\s<>"'\x00-\x1f]+|www\.[^\s<>"'\x00-\x1f]+)"#,
    )
    .unwrap()
});
const MARGIN: i32 = 12;
/// lines kept in the view
const KEEP: i32 = 6000;

fn event_symbol(k: &LineKind) -> Option<&'static str> {
    Some(match k {
        LineKind::Join => "→",
        LineKind::Part => "←",
        LineKind::Quit => "⇠",
        LineKind::Kick => "✖",
        LineKind::Nick => "↻",
        LineKind::Topic => "✎",
        LineKind::Mode => "⚙",
        LineKind::Invite => "✉",
        LineKind::Away => "☾",
        _ => return None,
    })
}

fn folded(k: &LineKind) -> bool {
    matches!(
        k,
        LineKind::Join | LineKind::Part | LineKind::Quit | LineKind::Nick
    )
}

pub struct TextPage {
    app: Weak<App>,
    buffer: u64,
    pub widget: gtk::ScrolledWindow,
    view: gtk::TextView,
    tb: gtk::TextBuffer,
    /// keep the view at the bottom as lines come in
    stick: Cell<bool>,
    last: Cell<(f64, f64)>,
    last_day: RefCell<Option<String>>,
    nick_tags: RefCell<HashMap<String, gtk::TextTag>>,
    fmt_tags: RefCell<HashMap<String, gtk::TextTag>>,
    indent_tags: RefCell<HashMap<i32, gtk::TextTag>>,
    /// tag -> the url it links to
    links: RefCell<HashMap<gtk::TextTag, String>>,
}

impl TextPage {
    pub fn new(app: &Rc<App>, buffer: u64) -> Rc<TextPage> {
        let tb = gtk::TextBuffer::new(None);
        let view = gtk::TextView::builder()
            .buffer(&tb)
            .editable(false)
            .cursor_visible(false)
            .wrap_mode(gtk::WrapMode::WordChar)
            .left_margin(MARGIN)
            .right_margin(MARGIN)
            .top_margin(8)
            .bottom_margin(8)
            .pixels_below_lines(3)
            .build();
        view.add_css_class("balloon-chat");
        let widget = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .hexpand(true)
            .child(&view)
            .build();
        let page = Rc::new(TextPage {
            app: Rc::downgrade(app),
            buffer,
            widget,
            view,
            tb,
            stick: Cell::new(true),
            last: Cell::new((0.0, 0.0)),
            last_day: RefCell::new(None),
            nick_tags: RefCell::new(HashMap::new()),
            fmt_tags: RefCell::new(HashMap::new()),
            indent_tags: RefCell::new(HashMap::new()),
            links: RefCell::new(HashMap::new()),
        });
        page.wire();
        page.reload();
        page
    }

    fn wire(self: &Rc<Self>) {
        // scrolling up with the wheel lets go of the bottom at once
        let wheel = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        wheel.set_propagation_phase(gtk::PropagationPhase::Capture);
        let me = Rc::downgrade(self);
        wheel.connect_scroll(move |_, _dx, dy| {
            if let Some(me) = me.upgrade()
                && dy < 0.0
            {
                me.stick.set(false);
            }
            glib::Propagation::Proceed
        });
        self.widget.add_controller(wheel);
        let adj = self.widget.vadjustment();
        let me = Rc::downgrade(self);
        adj.connect_value_changed(move |a| {
            let Some(me) = me.upgrade() else { return };
            let (value, upper) = (a.value(), a.upper());
            let (lv, lu) = me.last.get();
            let bottom = value + a.page_size() >= upper - 2.0;
            if bottom {
                me.stick.set(true);
            } else if value < lv && upper == lu {
                me.stick.set(false);
            }
            me.last.set((value, upper));
        });
        let me = Rc::downgrade(self);
        adj.connect_changed(move |_| {
            if let Some(me) = me.upgrade()
                && me.stick.get()
            {
                me.scroll_to_end();
            }
        });
        // links open with a click
        let click = gtk::GestureClick::new();
        let me = Rc::downgrade(self);
        click.connect_released(move |g, _n, x, y| {
            let Some(me) = me.upgrade() else { return };
            if me.tb.has_selection() {
                return;
            }
            if let Some(url) = me.link_at(x, y) {
                let parent = g
                    .widget()
                    .and_then(|w| w.root())
                    .and_downcast::<gtk::Window>();
                gtk::UriLauncher::new(&url).launch(
                    parent.as_ref(),
                    gtk::gio::Cancellable::NONE,
                    |_| {},
                );
            }
        });
        self.view.add_controller(click);
        let motion = gtk::EventControllerMotion::new();
        let me = Rc::downgrade(self);
        motion.connect_motion(move |_, x, y| {
            if let Some(me) = me.upgrade() {
                let cursor = if me.link_at(x, y).is_some() {
                    "pointer"
                } else {
                    "text"
                };
                me.view.set_cursor_from_name(Some(cursor));
            }
        });
        self.view.add_controller(motion);
    }

    fn link_at(&self, x: f64, y: f64) -> Option<String> {
        let (bx, by) =
            self.view
                .window_to_buffer_coords(gtk::TextWindowType::Widget, x as i32, y as i32);
        let it = self.view.iter_at_location(bx, by)?;
        let links = self.links.borrow();
        it.tags().iter().find_map(|t| links.get(t).cloned())
    }

    fn scroll_to_end(&self) {
        let adj = self.widget.vadjustment();
        adj.set_value(adj.upper() - adj.page_size());
    }

    fn theme(&self) -> &'static TextTheme {
        let app = self.app.upgrade();
        text_theme(
            &app.map(|a| a.settings.str("text_theme"))
                .unwrap_or_default(),
        )
    }

    fn dark(&self) -> bool {
        self.theme()
            .dark_bg()
            .unwrap_or_else(|| adw::StyleManager::default().is_dark())
    }

    fn make_tags(&self) {
        let table = self.tb.tag_table();
        for t in self.nick_tags.borrow_mut().drain().map(|(_, t)| t) {
            table.remove(&t);
        }
        for t in self.fmt_tags.borrow_mut().drain().map(|(_, t)| t) {
            table.remove(&t);
        }
        for t in self.indent_tags.borrow_mut().drain().map(|(_, t)| t) {
            table.remove(&t);
        }
        for t in self.links.borrow_mut().drain().map(|(t, _)| t) {
            table.remove(&t);
        }
        for name in [
            "time", "event", "hl", "link", "notice", "error", "day", "action", "motd",
        ] {
            if let Some(t) = table.lookup(name) {
                table.remove(&t);
            }
        }
        let th = self.theme();
        let dark = self.dark();
        let dim = th.dim.unwrap_or(if dark { "#9a9996" } else { "#77767b" });
        let accent = th
            .accent
            .unwrap_or(if dark { "#78aeed" } else { "#1c71d8" });
        let hl = th.hl.unwrap_or(if dark { "#4a3c10" } else { "#fcf3c8" });
        let tag = |name: &str| {
            let t = gtk::TextTag::new(Some(name));
            table.add(&t);
            t
        };
        let t = tag("time");
        t.set_foreground(Some(dim));
        t.set_scale(0.9);
        t.set_font_features(Some("tnum"));
        let t = tag("event");
        t.set_foreground(Some(dim));
        t.set_scale(0.95);
        let t = tag("motd");
        t.set_family(Some("Monospace"));
        t.set_scale(0.95);
        tag("hl").set_paragraph_background(Some(hl));
        let t = tag("link");
        t.set_foreground(Some(accent));
        t.set_underline(pango::Underline::Single);
        tag("notice").set_style(pango::Style::Italic);
        tag("action").set_style(pango::Style::Italic);
        let t = tag("error");
        t.set_foreground(Some(if dark { "#ff7b63" } else { "#e01b24" }));
        t.set_weight(700);
        let t = tag("day");
        t.set_foreground(Some(dim));
        t.set_justification(gtk::Justification::Center);
        t.set_scale(0.85);
        t.set_pixels_above_lines(6);
        t.set_pixels_below_lines(6);
        t.set_weight(700);
    }

    fn named(&self, name: &str) -> gtk::TextTag {
        self.tb.tag_table().lookup(name).expect("made in make_tags")
    }

    fn nick_tag(&self, nick: &str, own: bool) -> gtk::TextTag {
        let key = if own {
            "\0self".to_string()
        } else {
            nick.to_lowercase()
        };
        if let Some(t) = self.nick_tags.borrow().get(&key) {
            return t.clone();
        }
        let th = self.theme();
        let colours = self
            .app
            .upgrade()
            .is_some_and(|a| a.settings.bool("nick_colors"));
        let colour = if own {
            Some(
                th.accent
                    .unwrap_or(if self.dark() { "#78aeed" } else { "#1c71d8" }),
            )
        } else if colours {
            Some(th.nick_color(nick, self.dark()))
        } else {
            None
        };
        let t = self
            .tb
            .create_tag(None, &[("weight", &700)])
            .expect("anonymous tag");
        if let Some(c) = colour {
            t.set_foreground(Some(c));
        }
        self.nick_tags.borrow_mut().insert(key, t.clone());
        t
    }

    fn fmt_tag(&self, st: &Style) -> Option<gtk::TextTag> {
        if *st == Style::default() {
            return None;
        }
        let key = format!("{st:?}");
        if let Some(t) = self.fmt_tags.borrow().get(&key) {
            return Some(t.clone());
        }
        let t = self.tb.create_tag(None, &[]).expect("anonymous tag");
        let (mut fg, mut bg) = (st.fg.clone(), st.bg.clone());
        if st.reverse {
            (fg, bg) = (
                Some(bg.unwrap_or_else(|| "#ffffff".into())),
                Some(fg.unwrap_or_else(|| "#000000".into())),
            );
        }
        if st.bold {
            t.set_weight(700);
        }
        if st.italic {
            t.set_style(pango::Style::Italic);
        }
        if st.underline {
            t.set_underline(pango::Underline::Single);
        }
        if st.strike {
            t.set_strikethrough(true);
        }
        if st.mono {
            t.set_family(Some("Monospace"));
        }
        if self
            .app
            .upgrade()
            .is_some_and(|a| a.settings.bool("mirc_colors"))
        {
            t.set_foreground(fg.as_deref());
            t.set_background(bg.as_deref());
        }
        self.fmt_tags.borrow_mut().insert(key, t.clone());
        Some(t)
    }

    fn insert(&self, text: &str, tags: &[&gtk::TextTag]) {
        let mut end = self.tb.end_iter();
        let start = end.offset();
        self.tb.insert(&mut end, text);
        let a = self.tb.iter_at_offset(start);
        let b = self.tb.end_iter();
        for t in tags {
            self.tb.apply_tag(*t, &a, &b);
        }
    }

    /// Text with IRC's formatting and links.
    fn insert_text(&self, text: &str, base: &[&gtk::TextTag]) {
        for span in format_spans(text.to_string()) {
            let ft = self.fmt_tag(&span.style);
            let mut tags: Vec<&gtk::TextTag> = base.to_vec();
            if let Some(ft) = &ft {
                tags.push(ft);
            }
            let chunk = span.text.as_str();
            let mut pos = 0;
            for m in URL.find_iter(chunk) {
                if m.start() < pos {
                    continue;
                }
                if m.start() > pos {
                    self.insert(&chunk[pos..m.start()], &tags);
                }
                let found = m.as_str();
                let mut url = found
                    .trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '}', '\'', '"'])
                    .to_string();
                if url.contains('(') && found.ends_with(')') && !url.ends_with(')') {
                    url.push(')');
                }
                let target = if url.contains("://") {
                    url.clone()
                } else {
                    format!("https://{url}")
                };
                let lt = self.tb.create_tag(None, &[]).expect("anonymous tag");
                self.links.borrow_mut().insert(lt.clone(), target);
                let link = self.named("link");
                let mut ltags = tags.clone();
                ltags.push(&link);
                ltags.push(&lt);
                self.insert(&url, &ltags);
                pos = m.start() + url.len();
            }
            if pos < chunk.len() {
                self.insert(&chunk[pos..], &tags);
            }
        }
    }

    /// The pixel width of what comes before a message: [(text, scale, bold, italic)].
    fn width(&self, parts: &[(String, f64, bool, bool)]) -> i32 {
        let attrs = pango::AttrList::new();
        let mut text = String::new();
        for (t, scale, bold, italic) in parts {
            let a0 = text.len() as u32;
            text.push_str(t);
            let a1 = text.len() as u32;
            let add = |mut a: pango::Attribute| {
                a.set_start_index(a0);
                a.set_end_index(a1);
                attrs.insert(a);
            };
            add(pango::AttrFontFeatures::new("tnum").into());
            if *scale != 1.0 {
                add(pango::AttrFloat::new_scale(*scale).into());
            }
            if *bold {
                add(pango::AttrInt::new_weight(pango::Weight::Bold).into());
            }
            if *italic {
                add(pango::AttrInt::new_style(pango::Style::Italic).into());
            }
        }
        let lay = self.view.create_pango_layout(Some(&text));
        lay.set_attributes(Some(&attrs));
        lay.pixel_size().0
    }

    /// Wrapped lines start where the message text starts.
    fn indent_tag(&self, w: i32) -> gtk::TextTag {
        if let Some(t) = self.indent_tags.borrow().get(&w) {
            return t.clone();
        }
        // GTK 4: a negative indent moves the wrapped lines, not the first one
        let t = self
            .tb
            .create_tag(None, &[("left-margin", &MARGIN), ("indent", &-w)])
            .expect("anonymous tag");
        self.indent_tags.borrow_mut().insert(w, t.clone());
        t
    }

    pub fn reload(&self) {
        self.tb.set_text("");
        self.make_tags();
        *self.last_day.borrow_mut() = None;
        let Some(app) = self.app.upgrade() else {
            return;
        };
        for line in app.session.lines(self.buffer, 5000) {
            self.add_line(&line);
        }
        self.stick.set(true);
        let me = self.widget.clone();
        glib::idle_add_local_once(move || {
            let adj = me.vadjustment();
            adj.set_value(adj.upper() - adj.page_size());
        });
    }

    fn stamp(&self, t: f64) -> String {
        let Some(app) = self.app.upgrade() else {
            return String::new();
        };
        if !app.settings.bool("show_timestamps") {
            return String::new();
        }
        let mut fmt = app.settings.str("timestamp_format");
        if fmt.is_empty() {
            fmt = "%H:%M".into();
        }
        glib::DateTime::from_unix_local(t as i64)
            .ok()
            .and_then(|d| d.format(&fmt).ok())
            .map(|s| format!("{s}  "))
            .unwrap_or_default()
    }

    pub fn add_line(&self, line: &Line) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let name = app
            .bufs
            .borrow()
            .get(&self.buffer)
            .map(|b| b.info.name.clone())
            .unwrap_or_default();
        let Some(mut text) = line_words(line.clone(), name, language()) else {
            return;
        };
        if line.kind == LineKind::Notice && line.own {
            text = format!("→ {}", line.text);
        }
        // joins and the like: hidden, or (for now) shown like any other
        if folded(&line.kind) && !line.own && app.settings.str("joins") == "hide" {
            return;
        }
        let day = day_label(line.time);
        if self.last_day.borrow().as_deref() != Some(&day) {
            if self.tb.char_count() > 0 {
                self.insert("\n", &[]);
            }
            self.insert(&format!("— {day} —"), &[&self.named("day")]);
            *self.last_day.borrow_mut() = Some(day);
        }
        self.insert("\n", &[]);
        self.write(line, &text);
        if self.tb.line_count() > KEEP {
            let (mut a, mut b) = (
                self.tb.start_iter(),
                self.tb.iter_at_line(1000).unwrap_or(self.tb.end_iter()),
            );
            self.tb.delete(&mut a, &mut b);
        }
    }

    fn write(&self, line: &Line, text: &str) {
        let start = self.tb.end_iter().offset();
        let mut parts: Vec<(String, f64, bool, bool)> = Vec::new();
        let mut pre = |text: &str, tags: &[&gtk::TextTag], scale: f64, bold: bool, italic: bool| {
            self.insert(text, tags);
            parts.push((text.to_string(), scale, bold, italic));
        };
        let stamp = self.stamp(line.time);
        if !stamp.is_empty() {
            pre(&stamp, &[&self.named("time")], 0.9, false, false);
        }
        let nick = self.nick_tag(&line.nick, line.own);
        match line.kind {
            LineKind::Privmsg => {
                pre(&line.nick, &[&nick], 1.0, true, false);
                pre("  ", &[], 1.0, false, false);
                self.insert_text(text, &[]);
            }
            LineKind::Action => {
                let act = self.named("action");
                pre("• ", &[&act], 1.0, false, true);
                pre(&line.nick, &[&nick, &act], 1.0, true, true);
                pre(" ", &[&act], 1.0, false, true);
                self.insert_text(text, &[&act]);
            }
            LineKind::Notice => {
                let n = self.named("notice");
                pre("-", &[&n], 1.0, false, true);
                if !line.nick.is_empty() {
                    pre(&line.nick, &[&nick, &n], 1.0, true, true);
                }
                pre("-  ", &[&n], 1.0, false, true);
                self.insert_text(text, &[&n]);
            }
            LineKind::Error => {
                let e = self.named("error");
                pre("⚠  ", &[&e], 1.0, true, false);
                self.insert(&strip(text.to_string()), &[&e]);
            }
            LineKind::Motd => self.insert_text(text, &[&self.named("motd")]),
            ref k => {
                let ev = self.named("event");
                if let Some(sym) = event_symbol(k) {
                    pre(&format!("{sym}  "), &[&ev], 0.95, false, false);
                }
                self.insert_text(text, &[&ev]);
            }
        }
        let w = self.width(&parts);
        let (a, b) = (self.tb.iter_at_offset(start), self.tb.end_iter());
        self.tb.apply_tag(&self.indent_tag(w), &a, &b);
        if line.highlight {
            self.tb.apply_tag(&self.named("hl"), &a, &b);
        }
    }

    pub fn clear(&self) {
        self.reload();
    }
}
