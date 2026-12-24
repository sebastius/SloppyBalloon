//! A buffer as text: time, nick and message, with the colours and formatting of IRC, links,
//! a line per day, wrapped lines that start where the message starts, joins and the like
//! folded into one line, and previews of links.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::LazyLock;

use balloon_core::comic::text::{find_urls, is_image_url};
use balloon_core::format::{Style, format_spans, strip};
use balloon_core::model::{Line, LineKind};
use balloon_core::words::line_words;
use gtk::prelude::*;
use gtk::{glib, pango};
use regex::Regex;

use crate::app::App;
use crate::i18n::{day_label, language, tr, trf};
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
/// previews only for the last few lines: not a request for every link in the backlog
const PREVIEW_BACKLOG: usize = 30;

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

/// A run of joins, parts and nick changes shown as one line that opens with a click.
struct Fold {
    start: gtk::TextMark,
    end: gtk::TextMark,
    lines: Vec<(Line, String)>,
    open: bool,
    tag: gtk::TextTag,
}

fn names(nicks: &[&str]) -> String {
    let mut seen: Vec<&str> = Vec::new();
    for n in nicks {
        if !seen.contains(n) {
            seen.push(n);
        }
    }
    if seen.len() <= 4 {
        return seen.join(", ");
    }
    trf(
        "{names} and {n} more",
        &[
            ("names", &seen[..3].join(", ")),
            ("n", &(seen.len() - 3).to_string()),
        ],
    )
}

fn fold_summary(lines: &[(Line, String)]) -> String {
    let who = |k: LineKind| -> Vec<&str> {
        lines
            .iter()
            .filter(|(l, _)| l.kind == k)
            .map(|(l, _)| l.nick.as_str())
            .collect()
    };
    let mut parts = Vec::new();
    for (k, one, many) in [
        (LineKind::Join, "{n} joined", "{names} joined"),
        (LineKind::Part, "{n} left", "{names} left"),
        (LineKind::Quit, "{n} quit", "{names} quit"),
    ] {
        let w = who(k);
        let mut uniq = w.clone();
        uniq.dedup();
        uniq.sort();
        uniq.dedup();
        if uniq.len() == 1 {
            parts.push(trf(one, &[("n", w[0])]));
        } else if !w.is_empty() {
            parts.push(trf(many, &[("names", &names(&w))]));
        }
    }
    let nicks: Vec<&(Line, String)> = lines
        .iter()
        .filter(|(l, _)| l.kind == LineKind::Nick)
        .collect();
    for (l, text) in nicks.iter().take(3) {
        parts.push(match l.args.first() {
            Some(new) => trf("{o} is now known as {n}", &[("o", &l.nick), ("n", new)]),
            None => strip(text.clone()),
        });
    }
    if nicks.len() > 3 {
        parts.push(trf(
            "{n} more nick changes",
            &[("n", &(nicks.len() - 3).to_string())],
        ));
    }
    parts.join(" · ")
}

/// A link to a message's thread: this, then its id.
pub const THREAD_LINK: &str = "balloon-thread:";

pub struct TextPage {
    app: Weak<App>,
    buffer: u64,
    pub widget: gtk::ScrolledWindow,
    view: gtk::TextView,
    tb: gtk::TextBuffer,
    /// keep the view at the bottom as lines come in
    stick: Cell<bool>,
    last: Cell<(f64, f64)>,
    pending: Cell<bool>,
    last_day: RefCell<Option<String>>,
    nick_tags: RefCell<HashMap<String, gtk::TextTag>>,
    fmt_tags: RefCell<HashMap<String, gtk::TextTag>>,
    indent_tags: RefCell<HashMap<(i32, bool), gtk::TextTag>>,
    /// tag -> the url it links to
    links: RefCell<HashMap<gtk::TextTag, String>>,
    folds: RefCell<HashMap<gtk::TextTag, Rc<RefCell<Fold>>>>,
    fold: RefCell<Option<Rc<RefCell<Fold>>>>,
    /// where text goes in (None: at the end)
    ins: RefCell<Option<gtk::TextMark>>,
    /// a mention's line id -> where it is
    hl_marks: RefCell<HashMap<u64, gtk::TextMark>>,
    /// a line that can change (it has a message id) -> where it starts and ends
    line_marks: RefCell<HashMap<u64, (gtk::TextMark, gtk::TextMark)>>,
    /// The newest line shown (its id): a line the view got already from a reload is not added again.
    newest: Cell<u64>,
    /// What the search bar looks for: marked again when the text is made again.
    searching: RefCell<String>,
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
            .pixels_below_lines(2)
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
            pending: Cell::new(false),
            last_day: RefCell::new(None),
            nick_tags: RefCell::new(HashMap::new()),
            fmt_tags: RefCell::new(HashMap::new()),
            indent_tags: RefCell::new(HashMap::new()),
            links: RefCell::new(HashMap::new()),
            folds: RefCell::new(HashMap::new()),
            fold: RefCell::new(None),
            ins: RefCell::new(None),
            hl_marks: RefCell::new(HashMap::new()),
            line_marks: RefCell::new(HashMap::new()),
            newest: Cell::new(0),
            searching: RefCell::new(String::new()),
        });
        page.wire();
        page.reload();
        page
    }

    fn wire(self: &Rc<Self>) {
        // scrolling up lets go of the end at once (wheel, touchpad), however little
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
            me.last.set((value, upper));
            if value < lv - 0.5 && upper == lu {
                // moved up while the text stayed as long: the user did (scrollbar, keys)
                me.stick.set(false);
            } else if value >= upper - a.page_size() - 24.0 && !me.pending.get() {
                me.stick.set(true);
            }
            // at the top: older messages, where there are (Matrix, The Lounge)
            if value < 40.0
                && upper > a.page_size()
                && let Some(app) = me.app.upgrade()
            {
                app.more(me.buffer);
            }
        });
        let me = Rc::downgrade(self);
        adj.connect_changed(move |_| {
            let Some(me) = me.upgrade() else { return };
            if me.stick.get() && !me.pending.replace(true) {
                let w = Rc::downgrade(&me);
                glib::idle_add_local_once(move || {
                    if let Some(me) = w.upgrade() {
                        me.pending.set(false);
                        if me.stick.get() {
                            me.scroll_to_end();
                        }
                    }
                });
            }
        });
        let click = gtk::GestureClick::new();
        let me = Rc::downgrade(self);
        click.connect_released(move |_, _n, x, y| {
            let Some(me) = me.upgrade() else { return };
            if me.tb.has_selection() {
                return;
            }
            if let Some(url) = me.link_at(x, y) {
                // a message's thread: shown in a buffer of its own
                if let Some(msgid) = url.strip_prefix(THREAD_LINK) {
                    if let Some(app) = me.app.upgrade() {
                        app.open_thread(me.buffer, msgid);
                    }
                    return;
                }
                crate::preview::open(&me.widget, &url);
            } else if let Some(f) = me.fold_at(x, y) {
                me.toggle_fold(&f);
            }
        });
        self.view.add_controller(click);
        // a message to answer, react to or change: right-click or long press on it
        let (me, me2) = (Rc::downgrade(self), Rc::downgrade(self));
        crate::message::attach(
            self.view.upcast_ref(),
            move || me.upgrade()?.app.upgrade()?.window(),
            move |x, y| {
                let me = me2.upgrade()?;
                Some((me.buffer, me.line_at(x, y)?))
            },
        );
        let motion = gtk::EventControllerMotion::new();
        let me = Rc::downgrade(self);
        motion.connect_motion(move |_, x, y| {
            if let Some(me) = me.upgrade() {
                let hit = me.link_at(x, y).is_some() || me.fold_at(x, y).is_some();
                me.view
                    .set_cursor_from_name(Some(if hit { "pointer" } else { "text" }));
            }
        });
        self.view.add_controller(motion);
    }

    fn tags_at(&self, x: f64, y: f64) -> Vec<gtk::TextTag> {
        let (bx, by) =
            self.view
                .window_to_buffer_coords(gtk::TextWindowType::Widget, x as i32, y as i32);
        self.view
            .iter_at_location(bx, by)
            .map(|it| it.tags())
            .unwrap_or_default()
    }

    /// The line with a message id at (x, y) of the view.
    fn line_at(&self, x: f64, y: f64) -> Option<Line> {
        let app = self.app.upgrade()?;
        let (bx, by) =
            self.view
                .window_to_buffer_coords(gtk::TextWindowType::Widget, x as i32, y as i32);
        let at = self.view.iter_at_location(bx, by)?.offset();
        let id = self.line_marks.borrow().iter().find_map(|(id, (s, e))| {
            (self.tb.iter_at_mark(s).offset() <= at && at < self.tb.iter_at_mark(e).offset())
                .then_some(*id)
        })?;
        app.lines(self.buffer, 5000)
            .into_iter()
            .rev()
            .find(|l| l.id == id && !l.msgid.is_empty())
    }

    fn link_at(&self, x: f64, y: f64) -> Option<String> {
        let links = self.links.borrow();
        self.tags_at(x, y)
            .iter()
            .find_map(|t| links.get(t).cloned())
    }

    fn fold_at(&self, x: f64, y: f64) -> Option<Rc<RefCell<Fold>>> {
        let folds = self.folds.borrow();
        self.tags_at(x, y)
            .iter()
            .find_map(|t| folds.get(t).cloned())
    }

    fn scroll_to_end(&self) {
        let adj = self.widget.vadjustment();
        adj.set_value(adj.upper() - adj.page_size());
        self.stick.set(true);
    }

    pub fn page(&self, direction: f64) {
        let adj = self.widget.vadjustment();
        adj.set_value(adj.value() + direction * adj.page_size() * 0.9);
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
        let mut old: Vec<gtk::TextTag> = Vec::new();
        old.extend(self.nick_tags.borrow_mut().drain().map(|(_, t)| t));
        old.extend(self.fmt_tags.borrow_mut().drain().map(|(_, t)| t));
        old.extend(self.indent_tags.borrow_mut().drain().map(|(_, t)| t));
        old.extend(self.links.borrow_mut().drain().map(|(t, _)| t));
        old.extend(self.folds.borrow_mut().drain().map(|(t, _)| t));
        for name in [
            "time", "event", "hl", "link", "notice", "error", "day", "action", "motd",
        ] {
            old.extend(table.lookup(name));
        }
        for t in old {
            table.remove(&t);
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

    fn here(&self) -> gtk::TextIter {
        match &*self.ins.borrow() {
            Some(m) => self.tb.iter_at_mark(m),
            None => self.tb.end_iter(),
        }
    }

    fn insert(&self, text: &str, tags: &[&gtk::TextTag]) {
        let mut it = self.here();
        let start = it.offset();
        self.tb.insert(&mut it, text);
        let a = self.tb.iter_at_offset(start);
        for t in tags {
            self.tb.apply_tag(*t, &a, &it);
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

    /// Wrapped lines (and previews: first false) start where the message text starts.
    fn indent_tag(&self, w: i32, first: bool) -> gtk::TextTag {
        if let Some(t) = self.indent_tags.borrow().get(&(w, first)) {
            return t.clone();
        }
        // GTK 4: a negative indent moves the wrapped lines, not the first one
        let t = if first {
            self.tb
                .create_tag(None, &[("left-margin", &MARGIN), ("indent", &-w)])
        } else {
            self.tb.create_tag(None, &[("left-margin", &(MARGIN + w))])
        }
        .expect("anonymous tag");
        self.indent_tags.borrow_mut().insert((w, first), t.clone());
        t
    }

    pub fn reload(&self) {
        self.tb.set_text("");
        self.make_tags();
        *self.last_day.borrow_mut() = None;
        *self.fold.borrow_mut() = None;
        self.hl_marks.borrow_mut().clear();
        self.line_marks.borrow_mut().clear();
        self.newest.set(0);
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let lines = app.lines(self.buffer, 5000);
        let n = lines.len();
        for (i, line) in lines.iter().enumerate() {
            self.add(line, i + PREVIEW_BACKLOG >= n);
        }
        let q = self.searching.borrow().clone();
        self.mark_matches(&q);
        self.stick.set(true);
        let me = self.widget.clone();
        glib::idle_add_local_once(move || {
            let adj = me.vadjustment();
            adj.set_value(adj.upper() - adj.page_size());
        });
    }

    pub fn restyle(&self) {
        self.reload();
    }

    /// Written anew with lines in between: someone reading further up stays as far from
    /// the end as they were.
    pub fn reload_in_place(&self) {
        let (stick, adj) = (self.stick.get(), self.widget.vadjustment());
        let from_end = adj.upper() - adj.value();
        self.reload();
        if !stick {
            self.stick.set(false);
            let me = self.widget.clone();
            glib::idle_add_local_once(move || {
                let adj = me.vadjustment();
                adj.set_value((adj.upper() - from_end).max(0.0));
            });
        }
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
        if line.id != 0 && line.id <= self.newest.get() {
            return;
        }
        self.add(line, true);
    }

    fn add(&self, line: &Line, preview: bool) {
        self.newest.set(self.newest.get().max(line.id));
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let name = app.title_of(self.buffer);
        let Some(mut text) = line_words(line.clone(), name, language()) else {
            return;
        };
        if line.kind == LineKind::Notice && line.own {
            text = format!("→ {}", line.text);
        }
        let mode = app.settings.str("joins");
        let folds = folded(&line.kind) && !line.own;
        if folds && mode == "hide" {
            return;
        }
        let day = day_label(line.time);
        if self.last_day.borrow().as_deref() != Some(&day) {
            *self.fold.borrow_mut() = None;
            if self.tb.char_count() > 0 {
                self.insert("\n", &[]);
            }
            self.insert(&format!("— {day} —"), &[&self.named("day")]);
            *self.last_day.borrow_mut() = Some(day);
        }
        let compact = folds && mode == "compact";
        let open = self.fold.borrow().clone();
        if let (true, Some(f)) = (compact, open) {
            f.borrow_mut().lines.push((line.clone(), text));
            self.draw_fold(&f);
        } else {
            self.insert("\n", &[]);
            if compact {
                let end = self.tb.end_iter();
                let f = Rc::new(RefCell::new(Fold {
                    start: self.tb.create_mark(None, &end, true),
                    end: self.tb.create_mark(None, &end, true),
                    lines: vec![(line.clone(), text)],
                    open: false,
                    tag: self.tb.create_tag(None, &[]).expect("anonymous tag"),
                }));
                self.folds
                    .borrow_mut()
                    .insert(f.borrow().tag.clone(), f.clone());
                *self.fold.borrow_mut() = Some(f.clone());
                self.draw_fold(&f);
            } else {
                *self.fold.borrow_mut() = None;
                let w = self.write(line, &text);
                if preview
                    && matches!(
                        line.kind,
                        LineKind::Privmsg | LineKind::Action | LineKind::Notice
                    )
                {
                    self.previews(line, w);
                }
            }
        }
        if self.tb.line_count() > KEEP {
            let (mut a, mut b) = (
                self.tb.start_iter(),
                self.tb.iter_at_line(1000).unwrap_or(self.tb.end_iter()),
            );
            self.tb.delete(&mut a, &mut b);
            self.line_marks
                .borrow_mut()
                .retain(|_, (m, _)| self.tb.iter_at_mark(m).offset() > 0);
        }
    }

    /// A line changed (edited, deleted, reactions): written again where it is.
    pub fn change_line(&self, line: &Line) {
        let Some((start, end)) = self.line_marks.borrow().get(&line.id).cloned() else {
            return;
        };
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let Some(text) = line_words(line.clone(), app.title_of(self.buffer), language()) else {
            return;
        };
        let (mut a, mut b) = (self.tb.iter_at_mark(&start), self.tb.iter_at_mark(&end));
        self.tb.delete(&mut a, &mut b);
        let at = self.tb.iter_at_mark(&start);
        *self.ins.borrow_mut() = Some(self.tb.create_mark(None, &at, false));
        self.write(line, &text);
        self.tb.move_mark(&end, &self.here());
        if let Some(m) = self.ins.borrow_mut().take() {
            self.tb.delete_mark(&m);
        }
    }

    /// (Re)write a fold in place: one line if it holds one event, else a summary that opens.
    fn draw_fold(&self, f: &Rc<RefCell<Fold>>) {
        let fold = f.borrow();
        let (mut a, mut b) = (
            self.tb.iter_at_mark(&fold.start),
            self.tb.iter_at_mark(&fold.end),
        );
        self.tb.delete(&mut a, &mut b);
        let at = self.tb.iter_at_mark(&fold.start);
        *self.ins.borrow_mut() = Some(self.tb.create_mark(None, &at, false));
        if fold.lines.len() == 1 {
            let (l, t) = &fold.lines[0];
            self.write(l, t);
        } else {
            let start = self.here().offset();
            let stamp = self.stamp(fold.lines[0].0.time);
            if !stamp.is_empty() {
                self.insert(&stamp, &[&self.named("time")]);
            }
            let sign = if fold.open { "⊖" } else { "⊕" };
            self.insert(sign, &[&self.named("link")]);
            self.insert("  ", &[]);
            self.insert(&fold_summary(&fold.lines), &[&self.named("event")]);
            let w = self.width(&[
                (stamp, 0.9, false, false),
                (format!("{sign}  "), 1.0, false, false),
            ]);
            let a = self.tb.iter_at_offset(start);
            let here = self.here();
            self.tb.apply_tag(&fold.tag, &a, &here);
            self.tb.apply_tag(&self.indent_tag(w, true), &a, &here);
            if fold.open {
                for (l, t) in &fold.lines {
                    self.insert("\n", &[]);
                    self.write(l, t);
                }
            }
        }
        self.tb.move_mark(&fold.end, &self.here());
        if let Some(m) = self.ins.borrow_mut().take() {
            self.tb.delete_mark(&m);
        }
    }

    fn toggle_fold(&self, f: &Rc<RefCell<Fold>>) {
        if f.borrow().start.is_deleted() || f.borrow().lines.is_empty() {
            return;
        }
        let open = !f.borrow().open;
        f.borrow_mut().open = open;
        self.draw_fold(f);
    }

    /// Write one line where text goes in; returns the indent of its text.
    fn write(&self, line: &Line, text: &str) -> i32 {
        let start = self.here().offset();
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
                self.reply_of(line);
                if line.deleted || line.code == "undecryptable" {
                    self.insert(text, &[&self.named("event")]);
                } else {
                    self.insert_text(text, &[]);
                }
            }
            LineKind::Action => {
                let act = self.named("action");
                pre("• ", &[&act], 1.0, false, true);
                pre(&line.nick, &[&nick, &act], 1.0, true, true);
                pre(" ", &[&act], 1.0, false, true);
                self.reply_of(line);
                self.insert_text(text, &[&act]);
            }
            LineKind::Notice => {
                let n = self.named("notice");
                pre("-", &[&n], 1.0, false, true);
                if !line.nick.is_empty() {
                    pre(&line.nick, &[&nick, &n], 1.0, true, true);
                }
                pre("-  ", &[&n], 1.0, false, true);
                self.reply_of(line);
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
        self.marks_of(line);
        let w = self.width(&parts);
        let (a, b) = (self.tb.iter_at_offset(start), self.here());
        if !line.msgid.is_empty() || line.kind == LineKind::Privmsg && line.own {
            let mut m = self.line_marks.borrow_mut();
            if let Some((ms, me)) = m.get(&line.id) {
                self.tb.move_mark(ms, &a);
                self.tb.move_mark(me, &b);
            } else {
                m.insert(
                    line.id,
                    (
                        self.tb.create_mark(None, &a, true),
                        self.tb.create_mark(None, &b, true),
                    ),
                );
            }
        }
        self.tb.apply_tag(&self.indent_tag(w, true), &a, &b);
        if line.highlight {
            self.tb.apply_tag(&self.named("hl"), &a, &b);
            self.hl_marks
                .borrow_mut()
                .insert(line.id, self.tb.create_mark(None, &a, true));
        }
        w
    }

    /// An answer starts with what it answers: "↪ alice: who left the…".
    fn reply_of(&self, line: &Line) {
        let Some(q) = line.reply.as_ref().filter(|q| !q.text.is_empty()) else {
            return;
        };
        let mut t: String = strip(q.text.clone())
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if t.chars().count() > 50 {
            t = t.chars().take(49).collect::<String>() + "…";
        }
        let who = if q.nick.is_empty() {
            String::new()
        } else {
            format!("{}: ", q.nick)
        };
        self.insert(&format!("↪ {who}{t}  "), &[&self.named("event")]);
    }

    /// After a message: that it was edited, and its reactions.
    fn marks_of(&self, line: &Line) {
        if line.edited && !line.deleted {
            self.insert(&format!(" ({})", tr("edited")), &[&self.named("time")]);
        }
        if !line.reactions.is_empty() && !line.deleted {
            let r: Vec<String> = line
                .reactions
                .iter()
                .map(|r| {
                    if r.count > 1 {
                        format!("{} {}", r.key, r.count)
                    } else {
                        r.key.clone()
                    }
                })
                .collect();
            self.insert(&format!("   {}", r.join("  ")), &[&self.named("event")]);
        }
        if line.thread_replies > 0 {
            let n = line.thread_replies.to_string();
            self.insert("   💬 ", &[&self.named("event")]);
            let lt = self.tb.create_tag(None, &[]).expect("anonymous tag");
            self.links
                .borrow_mut()
                .insert(lt.clone(), format!("{THREAD_LINK}{}", line.msgid));
            self.insert(
                &trf("{n} in thread", &[("n", &n)]),
                &[&self.named("link"), &lt],
            );
        }
    }

    // ------------------------------------------------------------ previews

    fn previews(&self, line: &Line, indent: i32) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let (pics, links) = (
            app.settings.bool("image_previews"),
            app.settings.bool("link_previews"),
        );
        let mut urls: Vec<String> = find_urls(&strip(line.text.clone()))
            .into_iter()
            .take(3)
            .map(|u| u.2)
            .collect();
        if !(pics || links) {
            urls.clear();
        }
        // a Matrix picture comes through our own server: always shown
        if crate::app::shows_picture(line) {
            urls.insert(0, crate::preview::media_url(self.buffer, &line.msgid));
        }
        if urls.is_empty() {
            return;
        }
        let mark = self.tb.create_mark(None, &self.tb.end_iter(), true);
        for url in urls {
            let link = if crate::preview::media_of(&url).is_some() {
                false
            } else if links {
                true
            } else if pics && is_image_url(&url) {
                false
            } else {
                continue;
            };
            let (tb, view, mark, u) = (
                self.tb.clone(),
                self.view.clone(),
                mark.clone(),
                url.clone(),
            );
            let a = Rc::downgrade(&app);
            let me = self.indent_tag(indent, false);
            app.previews.get(&url, link, move |res| {
                let (Some(res), Some(app)) = (res, a.upgrade()) else {
                    return;
                };
                if mark.is_deleted()
                    || (res.image_only
                        && !app.settings.bool("image_previews")
                        && crate::preview::media_of(&u).is_none())
                {
                    return;
                }
                let Some(w) = crate::preview::widget(&u, &res) else {
                    return;
                };
                let mut it = tb.iter_at_mark(&mark);
                tb.insert(&mut it, "\n");
                let start = it.offset();
                let anchor = tb.create_child_anchor(&mut it);
                view.add_child_at_anchor(&w, &anchor);
                tb.apply_tag(&me, &tb.iter_at_offset(start), &it);
                tb.move_mark(&mark, &it);
            });
        }
    }

    // ------------------------------------------------------------ search

    /// Mark everything that matches q (case ignored) and go to the newest; how many there are.
    pub fn search(&self, q: &str) -> usize {
        self.search_clear();
        *self.searching.borrow_mut() = q.to_string();
        let n = self.mark_matches(q);
        if n > 0 {
            self.tb.place_cursor(&self.tb.end_iter());
            self.search_step(q, true);
        }
        n
    }

    /// Mark what matches q; how many.
    fn mark_matches(&self, q: &str) -> usize {
        if q.is_empty() {
            return 0;
        }
        let table = self.tb.tag_table();
        let tag = table.lookup("search").unwrap_or_else(|| {
            let t = gtk::TextTag::builder()
                .name("search")
                .background_rgba(&gtk::gdk::RGBA::new(0.96, 0.83, 0.18, 0.55))
                .build();
            table.add(&t);
            t
        });
        let flags = gtk::TextSearchFlags::CASE_INSENSITIVE | gtk::TextSearchFlags::VISIBLE_ONLY;
        let mut it = self.tb.start_iter();
        let mut n = 0;
        while let Some((a, b)) = it.forward_search(q, flags, None) {
            self.tb.apply_tag(&tag, &a, &b);
            n += 1;
            it = b;
        }
        n
    }

    /// The match before (older) or after the one shown.
    pub fn search_step(&self, q: &str, older: bool) -> bool {
        let flags = gtk::TextSearchFlags::CASE_INSENSITIVE | gtk::TextSearchFlags::VISIBLE_ONLY;
        let (from, to) = self.tb.selection_bounds().unwrap_or_else(|| {
            let c = self.tb.iter_at_mark(&self.tb.get_insert());
            (c, c)
        });
        let hit = if older {
            from.backward_search(q, flags, None)
        } else {
            to.forward_search(q, flags, None)
        };
        let Some((a, b)) = hit else { return false };
        self.tb.select_range(&a, &b);
        self.stick.set(false);
        let mark = self.tb.create_mark(None, &a, true);
        self.view.scroll_to_mark(&mark, 0.1, true, 0.0, 0.4);
        self.tb.delete_mark(&mark);
        true
    }

    pub fn search_clear(&self) {
        self.searching.borrow_mut().clear();
        if let Some(t) = self.tb.tag_table().lookup("search") {
            self.tb
                .remove_tag(&t, &self.tb.start_iter(), &self.tb.end_iter());
        }
        let end = self.tb.end_iter();
        self.tb.select_range(&end, &end);
    }

    /// Scroll a mention into view.
    pub fn show_line(&self, line: u64) -> bool {
        let Some(mark) = self.hl_marks.borrow().get(&line).cloned() else {
            return false;
        };
        if mark.is_deleted() {
            return false;
        }
        self.stick.set(false);
        self.view.scroll_to_mark(&mark, 0.0, true, 0.0, 0.3);
        true
    }

    pub fn clear(&self) {
        self.reload();
    }
}
