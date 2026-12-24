//! The comic: the core draws the panels (ComicRenderer); here the comic view of a buffer (its
//! panels in rows that fill the window width), the characters' portraits and the picker.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use adw::prelude::*;
use balloon_core::comic::draw::{
    ComicRenderer, ComicTheme, ComicWords, Drawing, LinkArea, MESSAGE_LINK,
};
use balloon_core::comic::engine::Panel;
use gtk::{cairo, glib};

use crate::app::App;
use crate::i18n::tr;
use crate::theme::comic_theme;

/// a panel's size in the core's units
const PW: f64 = 252.0;
const PH: f64 = 252.0;
const GAP: f64 = 14.0;
/// Comic Chat: MINUNITPANELWIDTH, 2.3 inch
const MIN_PANEL: f64 = 200.0;

/// A drawing of the core's as a Cairo surface (its bytes are Cairo's ARGB32).
pub fn surface(d: Drawing) -> Option<cairo::ImageSurface> {
    let (w, h) = (d.width as i32, d.height as i32);
    cairo::ImageSurface::create_for_data(d.bgra, cairo::Format::ARgb32, w, h, w * 4).ok()
}

/// The renderers, one per look (lettering, paper, background, name tags).
#[derive(Default)]
pub struct Renderers {
    made: RefCell<HashMap<String, Arc<ComicRenderer>>>,
}

impl Renderers {
    pub fn clear(&self) {
        self.made.borrow_mut().clear();
    }

    /// The renderer for a background (None: the default one).
    pub fn get(&self, app: &App, background: Option<String>) -> Arc<ComicRenderer> {
        let s = &app.settings;
        let th = comic_theme(&s.str("comic_theme"));
        let dark = app.comic_dark();
        let (ink, paper, tag) = if dark {
            (th.dark_ink, th.dark_paper, th.dark_tag)
        } else {
            (th.ink, th.paper, th.tag)
        };
        let mut font = s.str("comic_font");
        if font.is_empty() {
            font = "Comic Relief".into();
        }
        let size = s.get("comic_font_size").as_f64().unwrap_or(11.0);
        let tags = s.bool("name_tags");
        let key = format!("{font}|{size}|{}|{dark}|{background:?}|{tags}", th.key);
        if let Some(r) = self.made.borrow().get(&key) {
            return r.clone();
        }
        let words = ComicWords {
            starring: tr("Starring"),
            shares: tr("{nick} shares:"),
            loading: tr("Loading picture…"),
            no_picture: tr("No picture"),
        };
        let theme = ComicTheme {
            ink: ink.to_vec(),
            paper: paper.to_vec(),
            tag: tag.to_vec(),
            invert: dark,
        };
        let r = ComicRenderer::new(app.art.clone(), font, size, theme, background, tags, words);
        self.made.borrow_mut().insert(key, r.clone());
        r
    }
}

// ---------------------------------------------------------------- the comic view

pub struct ComicView {
    app: Weak<App>,
    buffer: u64,
    pub widget: gtk::Overlay,
    area: gtk::DrawingArea,
    adj: gtk::Adjustment,
    scrollbar: gtk::Scrollbar,
    empty: adw::StatusPage,
    cache: RefCell<HashMap<u64, ((u64, i32, i32), cairo::ImageSurface)>>,
    links: RefCell<HashMap<u64, Vec<LinkArea>>>,
    cols: Cell<usize>,
    pw: Cell<f64>,
    ph: Cell<f64>,
    x0: Cell<f64>,
    size: Cell<(i32, i32)>,
    stick: Cell<bool>,
}

impl ComicView {
    pub fn new(app: &Rc<App>, buffer: u64) -> Rc<ComicView> {
        let adj = gtk::Adjustment::new(0.0, 0.0, 1.0, 40.0, 1.0, 1.0);
        // the area is as big as the window; scrolling is ours (a widget as tall as the whole
        // comic would exceed texture limits)
        let area = gtk::DrawingArea::builder()
            .hexpand(true)
            .vexpand(true)
            .build();
        let scrollbar = gtk::Scrollbar::new(gtk::Orientation::Vertical, Some(&adj));
        let bx = gtk::Box::builder().hexpand(true).vexpand(true).build();
        bx.append(&area);
        bx.append(&scrollbar);
        let widget = gtk::Overlay::new();
        widget.set_child(Some(&bx));
        let empty = adw::StatusPage::builder()
            .icon_name("balloon-symbolic")
            .title(tr("No comic yet"))
            .description(tr("When people talk here, it becomes a comic strip."))
            .can_target(false)
            .build();
        empty.add_css_class("compact");
        widget.add_overlay(&empty);
        let v = Rc::new(ComicView {
            app: Rc::downgrade(app),
            buffer,
            widget,
            area,
            adj,
            scrollbar,
            empty,
            cache: RefCell::new(HashMap::new()),
            links: RefCell::new(HashMap::new()),
            cols: Cell::new(1),
            pw: Cell::new(300.0),
            ph: Cell::new(300.0),
            x0: Cell::new(0.0),
            size: Cell::new((0, 0)),
            stick: Cell::new(true),
        });
        v.wire();
        v.relayout();
        v
    }

    fn wire(self: &Rc<Self>) {
        let me = Rc::downgrade(self);
        self.area.set_draw_func(move |_, cr, w, h| {
            if let Some(me) = me.upgrade() {
                me.draw(cr, w, h);
            }
        });
        let me = Rc::downgrade(self);
        self.area.connect_resize(move |_, w, h| {
            if let Some(me) = me.upgrade() {
                me.size.set((w, h));
                me.relayout();
            }
        });
        let sc = gtk::EventControllerScroll::new(
            gtk::EventControllerScrollFlags::VERTICAL | gtk::EventControllerScrollFlags::KINETIC,
        );
        let me = Rc::downgrade(self);
        sc.connect_scroll(move |c, _dx, dy| {
            if let Some(me) = me.upgrade() {
                let step = if c.unit() == gtk::gdk::ScrollUnit::Surface {
                    dy
                } else {
                    dy * 60.0
                };
                let a = &me.adj;
                a.set_value((a.value() + step).clamp(0.0, (a.upper() - a.page_size()).max(0.0)));
            }
            glib::Propagation::Stop
        });
        self.area.add_controller(sc);
        let click = gtk::GestureClick::new();
        let me = Rc::downgrade(self);
        click.connect_released(move |_, _n, x, y| {
            if let Some(me) = me.upgrade()
                && let Some(url) = me.link_at(x, y)
                && !url.starts_with(MESSAGE_LINK)
            {
                if let Some(msgid) = url.strip_prefix(crate::textview::THREAD_LINK) {
                    if let Some(app) = me.app.upgrade() {
                        app.open_thread(me.buffer, msgid);
                    }
                    return;
                }
                crate::preview::open(&me.widget, &url);
            }
        });
        self.area.add_controller(click);
        let (me, me2) = (Rc::downgrade(self), Rc::downgrade(self));
        crate::message::attach(
            self.area.upcast_ref(),
            move || me.upgrade()?.app.upgrade()?.window(),
            move |x, y| {
                let me = me2.upgrade()?;
                let msgid = me.message_at(x, y)?;
                Some((me.buffer, me.app.upgrade()?.line_of(me.buffer, &msgid)?))
            },
        );
        let motion = gtk::EventControllerMotion::new();
        let me = Rc::downgrade(self);
        motion.connect_motion(move |_, x, y| {
            if let Some(me) = me.upgrade() {
                let c = if me
                    .link_at(x, y)
                    .is_some_and(|u| !u.starts_with(MESSAGE_LINK))
                {
                    "pointer"
                } else {
                    "default"
                };
                me.area.set_cursor_from_name(Some(c));
            }
        });
        self.area.add_controller(motion);
        let me = Rc::downgrade(self);
        self.adj.connect_value_changed(move |a| {
            if let Some(me) = me.upgrade() {
                me.stick.set(a.value() >= a.upper() - a.page_size() - 24.0);
                me.area.queue_draw();
                // at the top: older messages, where there are (Matrix, The Lounge)
                if a.value() < 40.0
                    && a.upper() > a.page_size()
                    && let Some(app) = me.app.upgrade()
                {
                    app.more(me.buffer);
                }
            }
        });
    }

    fn panels(&self) -> Rc<RefCell<Vec<Panel>>> {
        self.app
            .upgrade()
            .and_then(|a| {
                a.comics
                    .borrow()
                    .get(&self.buffer)
                    .map(|c| c.panels.clone())
            })
            .unwrap_or_default()
    }

    /// Panels came in before others (older messages): drawn again, the same panels kept in
    /// view.
    pub fn restyle_in_place(&self) {
        let from_end = self.adj.upper() - self.adj.value();
        self.restyle();
        if !self.stick.get() {
            self.adj.set_value((self.adj.upper() - from_end).max(0.0));
        }
    }

    /// Settings changed: everything drawn again.
    pub fn restyle(&self) {
        self.cache.borrow_mut().clear();
        self.relayout();
        self.area.queue_draw();
    }

    fn relayout(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        // Comic Chat's CPageView::GetProspectivePanelWidth: n square panels fill the width,
        // then shrink so that a whole number of rows fits the height
        let (w, h) = self.size.get();
        let (w, h) = (
            if w > 0 { w as f64 } else { 900.0 },
            if h > 0 { h as f64 } else { 700.0 },
        );
        let mut cols = app
            .settings
            .get("comic_panels_per_row")
            .as_f64()
            .unwrap_or(2.0)
            .max(1.0) as usize;
        let mut pw;
        loop {
            pw = (w - GAP * (cols as f64 + 1.0)) / cols as f64;
            let rows_fit = ((h - GAP) / (pw + GAP)).ceil().max(1.0);
            pw = pw.min((h - GAP * (rows_fit + 1.0)) / rows_fit);
            if pw >= MIN_PANEL || cols == 1 {
                break;
            }
            cols -= 1;
        }
        let pw = pw.max(80.0);
        self.cols.set(cols);
        self.pw.set(pw);
        let ph = pw * PH / PW;
        self.ph.set(ph);
        let n = self.panels().borrow().len();
        self.empty.set_visible(n == 0);
        let rows = n.div_ceil(cols);
        let total = rows as f64 * (ph + GAP) + GAP;
        let page = (self.size.get().1 as f64).max(1.0);
        let stick = self.stick.get();
        let value = self.adj.value().min((total - page).max(0.0));
        self.adj
            .configure(value, 0.0, total.max(page), 40.0, page * 0.9, page);
        self.scrollbar.set_visible(total > page);
        if stick {
            self.adj.set_value((total - page).max(0.0));
        }
        self.x0
            .set((w - (cols as f64 * pw + (cols as f64 - 1.0) * GAP)) / 2.0);
    }

    /// The panels in view (whole rows), as a picture at twice the size: to save or share.
    pub fn picture_of_view(&self) -> Option<cairo::ImageSurface> {
        let app = self.app.upgrade()?;
        let panels = self.panels();
        let panels = panels.borrow();
        if panels.is_empty() {
            return None;
        }
        let (cols, pw, ph) = (self.cols.get().max(1), self.pw.get(), self.ph.get());
        let (y0, y1) = (self.adj.value(), self.adj.value() + self.adj.page_size());
        let rows: Vec<usize> = (0..panels.len().div_ceil(cols))
            .filter(|r| {
                let y = GAP + *r as f64 * (ph + GAP);
                y + ph > y0 + ph / 3.0 && y < y1 - ph / 3.0
            })
            .collect();
        let (first, last) = match (rows.first(), rows.last()) {
            (Some(f), Some(l)) => (*f, *l),
            _ => {
                let l = (panels.len() - 1) / cols;
                (l, l)
            }
        };
        let n_rows = last - first + 1;
        let used = (first * cols..((last + 1) * cols).min(panels.len())).count();
        let n_cols = used.min(cols);
        const K: i32 = 2;
        let width = ((n_cols as f64 * (pw + GAP) + GAP) * K as f64).round() as i32;
        let height = ((n_rows as f64 * (ph + GAP) + GAP) * K as f64).round() as i32;
        let out = cairo::ImageSurface::create(cairo::Format::Rgb24, width, height).ok()?;
        let cr = cairo::Context::new(&out).ok()?;
        let th = comic_theme(&app.settings.str("comic_theme"));
        let page = if adw::StyleManager::default().is_dark() {
            th.page_dark
        } else {
            th.page_light
        };
        cr.set_source_rgb(page[0], page[1], page[2]);
        let _ = cr.paint();
        for i in first * cols..((last + 1) * cols).min(panels.len()) {
            let Some(s) = self.surface_of(&app, &panels[i], K) else {
                continue;
            };
            let (r, c) = (i / cols - first, i % cols);
            let x = (GAP + c as f64 * (pw + GAP)) * K as f64;
            let y = (GAP + r as f64 * (ph + GAP)) * K as f64;
            let _ = cr.set_source_surface(&s, x.round(), y.round());
            let _ = cr.paint();
        }
        drop(cr);
        Some(out)
    }

    fn rect(&self, i: usize) -> (f64, f64) {
        let cols = self.cols.get();
        let (r, c) = (i / cols, i % cols);
        (
            self.x0.get() + c as f64 * (self.pw.get() + GAP),
            GAP + r as f64 * (self.ph.get() + GAP),
        )
    }

    /// The link or picture under (x, y) in the area.
    fn link_at(&self, x: f64, y: f64) -> Option<String> {
        self.area_at(x, y, |_| true)
    }

    /// The message whose balloon is at (x, y).
    fn message_at(&self, x: f64, y: f64) -> Option<String> {
        self.area_at(x, y, |u| u.starts_with(MESSAGE_LINK))
            .map(|u| u[MESSAGE_LINK.len()..].to_string())
    }

    /// The first link area at (x, y) whose url passes want.
    fn area_at(&self, x: f64, y: f64, want: impl Fn(&str) -> bool) -> Option<String> {
        let y = y + self.adj.value();
        let panels = self.panels();
        let panels = panels.borrow();
        let (pw, ph) = (self.pw.get(), self.ph.get());
        for (i, p) in panels.iter().enumerate() {
            let (px, py) = self.rect(i);
            if px <= x && x < px + pw && py <= y && y < py + ph {
                let (u, v) = ((x - px) * PW / pw, (y - py) * PH / ph);
                let links = self.links.borrow();
                return links.get(&p.seq).and_then(|ls| {
                    ls.iter()
                        .find(|l| {
                            want(&l.url)
                                && l.x - 2.0 <= u
                                && u <= l.x + l.w + 2.0
                                && l.y - 2.0 <= v
                                && v <= l.y + l.h + 2.0
                        })
                        .map(|l| l.url.clone())
                });
            }
        }
        None
    }

    /// A panel came (new) or changed.
    pub fn panel_changed(&self, new: bool) {
        if new {
            self.relayout();
        }
        self.area.queue_draw();
        if self.stick.get() {
            let adj = self.adj.clone();
            glib::idle_add_local_once(move || adj.set_value(adj.upper() - adj.page_size()));
        }
    }

    /// Scroll to a panel (a mention).
    pub fn show_panel(&self, seq: u64) -> bool {
        let i = self.panels().borrow().iter().position(|p| p.seq == seq);
        let Some(i) = i else { return false };
        self.stick.set(false);
        let (_x, y) = self.rect(i);
        let a = &self.adj;
        a.set_value((y - GAP).clamp(0.0, (a.upper() - a.page_size()).max(0.0)));
        true
    }

    pub fn page(&self, direction: f64) {
        self.adj
            .set_value(self.adj.value() + direction * (self.ph.get() + GAP));
    }

    pub fn cleared(&self) {
        self.cache.borrow_mut().clear();
        self.links.borrow_mut().clear();
        self.stick.set(true);
        self.relayout();
        self.area.queue_draw();
    }

    fn surface_of(&self, app: &App, p: &Panel, scale: i32) -> Option<cairo::ImageSurface> {
        let (w, h) = (
            (self.pw.get() * scale as f64).round() as i32,
            (self.ph.get() * scale as f64).round() as i32,
        );
        if let Some((key, s)) = self.cache.borrow().get(&p.seq)
            && *key == (p.rev, w, h)
        {
            return Some(s.clone());
        }
        let r = app.renderer_for(self.buffer);
        let (pic, loading) = if p.kind == "image" {
            app.picture(self.buffer, &p.url)
        } else {
            (None, false)
        };
        let d = r.panel(
            p.clone(),
            w.max(1) as u32,
            h.max(1) as u32,
            pic.map(|p| (*p).clone()),
            loading,
        )?;
        self.links.borrow_mut().insert(p.seq, d.links.clone());
        let s = surface(d)?;
        let mut cache = self.cache.borrow_mut();
        if cache.len() > 200 {
            let old: Vec<u64> = cache.keys().copied().take(50).collect();
            for k in old {
                cache.remove(&k);
            }
        }
        cache.insert(p.seq, ((p.rev, w, h), s.clone()));
        Some(s)
    }

    fn draw(&self, cr: &cairo::Context, _w: i32, height: i32) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let th = comic_theme(&app.settings.str("comic_theme"));
        let dark = adw::StyleManager::default().is_dark();
        let page = if dark { th.page_dark } else { th.page_light };
        cr.set_source_rgb(page[0], page[1], page[2]);
        let _ = cr.paint();
        let panels = self.panels();
        let panels = panels.borrow();
        let scale = self.widget.scale_factor().max(1);
        let y0 = self.adj.value();
        let y1 = y0 + height as f64;
        let (pw, ph) = (self.pw.get(), self.ph.get());
        for (i, p) in panels.iter().enumerate() {
            let (x, y) = self.rect(i);
            if y + ph < y0 - 2.0 || y > y1 + 2.0 {
                continue;
            }
            let Some(s) = self.surface_of(&app, p, scale) else {
                continue;
            };
            let _ = cr.save();
            // soft shadow
            cr.set_source_rgba(0.0, 0.0, 0.0, if dark { 0.4 } else { 0.18 });
            cr.rectangle(x + 3.0, y - y0 + 4.0, pw, ph);
            let _ = cr.fill();
            cr.translate(x, y - y0);
            cr.scale(1.0 / scale as f64, 1.0 / scale as f64);
            let _ = cr.set_source_surface(&s, 0.0, 0.0);
            let _ = cr.paint();
            let _ = cr.restore();
        }
    }
}

// ---------------------------------------------------------------- portraits and the picker

/// A character's face, as in the title panel.
#[derive(Clone)]
pub struct Portrait {
    pub widget: gtk::DrawingArea,
    look: Rc<RefCell<String>>,
}

impl Portrait {
    pub fn new(app: &Rc<App>, look: &str, size: i32) -> Portrait {
        let widget = gtk::DrawingArea::builder()
            .content_width(size)
            .content_height(size)
            .build();
        let look = Rc::new(RefCell::new(look.to_string()));
        let (a, l) = (Rc::downgrade(app), look.clone());
        widget.set_draw_func(move |area, cr, w, h| {
            let Some(app) = a.upgrade() else { return };
            let k = area.scale_factor().max(1) as f64;
            let side = (w.min(h) - 1) as f64;
            let px = ((side + 1.0) * k).round().max(1.0) as u32;
            let r = app.renderers.get(&app, None);
            if let Some(s) = r.portrait(l.borrow().clone(), px, px, k).and_then(surface) {
                cr.scale(1.0 / k, 1.0 / k);
                let _ = cr.set_source_surface(&s, 0.0, 0.0);
                let _ = cr.paint();
            }
        });
        Portrait { widget, look }
    }

    pub fn set_look(&self, look: &str) {
        if *self.look.borrow() != look {
            *self.look.borrow_mut() = look.to_string();
            self.widget.queue_draw();
        }
    }

    pub fn redraw(&self) {
        self.widget.queue_draw();
    }
}

/// A grid of all characters; picked(name) when one is chosen.
pub fn character_picker(app: &Rc<App>, picked: impl Fn(String) + 'static) -> gtk::Popover {
    let pop = gtk::Popover::new();
    let bx = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(8)
        .margin_top(8)
        .margin_bottom(8)
        .margin_start(8)
        .margin_end(8)
        .build();
    let title = gtk::Label::builder()
        .label(tr("Your character"))
        .xalign(0.0)
        .build();
    title.add_css_class("heading");
    bx.append(&title);
    let flow = gtk::FlowBox::builder()
        .max_children_per_line(6)
        .min_children_per_line(4)
        .selection_mode(gtk::SelectionMode::None)
        .row_spacing(4)
        .column_spacing(4)
        .homogeneous(true)
        .build();
    let picked = Rc::new(picked);
    for name in app.art.names() {
        let cap = capitalize(&name);
        let b = gtk::Button::builder().tooltip_text(&cap).build();
        b.add_css_class("flat");
        let v = gtk::Box::new(gtk::Orientation::Vertical, 2);
        v.append(&Portrait::new(app, &name, 52).widget);
        let lab = gtk::Label::new(Some(&cap));
        lab.add_css_class("caption");
        v.append(&lab);
        b.set_child(Some(&v));
        let (p, f) = (pop.downgrade(), picked.clone());
        b.connect_clicked(move |_| {
            if let Some(p) = p.upgrade() {
                p.popdown();
            }
            f(name.clone());
        });
        flow.append(&b);
    }
    let sw = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .min_content_height(360)
        .min_content_width(420)
        .propagate_natural_height(true)
        .child(&flow)
        .build();
    bx.append(&sw);
    pop.set_child(Some(&bx));
    pop
}

pub fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}
