//! Picture and link previews: the core fetches them (with size limits); here they are kept
//! and their pictures made into textures (and into the core's pictures, for comic panels).
//!
//! Both are off by default: fetching a link tells its site that you saw it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use balloon_core::comic::draw::Picture;
use balloon_core::http::{Preview, PreviewKind, PreviewListener, fetch_preview};
use gtk::gdk_pixbuf::{Pixbuf, PixbufLoader};
use gtk::prelude::*;
use gtk::{gdk, glib};

/// longest side of a kept picture
const THUMB: i32 = 1024;
const CACHE: usize = 300;

/// What a preview shows.
pub struct Shown {
    /// a picture only, or a page's card
    pub image_only: bool,
    pub title: String,
    pub description: String,
    pub site: String,
    pub texture: Option<gdk::Texture>,
    /// the picture for a comic panel (RGBA)
    pub picture: Option<Arc<Picture>>,
}

type Done = Box<dyn FnOnce(Option<Rc<Shown>>)>;

/// The file in a Matrix message, as a link: balloon-media:<buffer>/<msgid>.
pub const MEDIA_LINK: &str = "balloon-media:";

pub fn media_url(buffer: u64, msgid: &str) -> String {
    format!("{MEDIA_LINK}{buffer}/{msgid}")
}

/// The buffer and message of a media link.
pub fn media_of(url: &str) -> Option<(u64, String)> {
    let (b, id) = url.strip_prefix(MEDIA_LINK)?.split_once('/')?;
    Some((b.parse().ok()?, id.to_string()))
}

type MediaHandler = Rc<dyn Fn(u64, &str, bool)>;

thread_local! {
    /// What gets a message's file: (buffer, msgid, only a small picture).
    static MEDIA: RefCell<Option<MediaHandler>> = const { RefCell::new(None) };
}

pub fn set_media_handler(f: impl Fn(u64, &str, bool) + 'static) {
    MEDIA.with(|m| *m.borrow_mut() = Some(Rc::new(f)));
}

fn media(buffer: u64, msgid: &str, preview: bool) {
    if let Some(f) = MEDIA.with(|m| m.borrow().clone()) {
        f(buffer, msgid, preview);
    }
}

#[derive(Default)]
pub struct Previews {
    cache: RefCell<HashMap<(String, bool), Option<Rc<Shown>>>>,
    order: RefCell<Vec<(String, bool)>>,
    waiting: RefCell<HashMap<(String, bool), Vec<Done>>>,
    tx: RefCell<Option<async_channel::Sender<(String, bool, Option<Preview>)>>>,
}

struct ToMain(async_channel::Sender<(String, bool, Option<Preview>)>);

impl PreviewListener for ToMain {
    fn on_preview(&self, url: String, want: PreviewKind, preview: Option<Preview>) {
        let _ = self
            .0
            .send_blocking((url, want == PreviewKind::Link, preview));
    }
}

fn pixbuf(data: &[u8]) -> Option<Pixbuf> {
    let loader = PixbufLoader::new();
    loader.connect_size_prepared(|ld, w, h| {
        let k = (THUMB as f64 / w.max(h).max(1) as f64).min(1.0);
        if k < 1.0 {
            ld.set_size(
                ((w as f64 * k) as i32).max(1),
                ((h as f64 * k) as i32).max(1),
            );
        }
    });
    let ok = loader.write(data).is_ok();
    let closed = loader.close().is_ok();
    if !(ok && closed) {
        return None;
    }
    loader.pixbuf()
}

fn rgba(pb: &Pixbuf) -> Picture {
    let pb = if pb.has_alpha() {
        pb.clone()
    } else {
        pb.add_alpha(false, 0, 0, 0).unwrap_or(pb.clone())
    };
    let (w, h, stride) = (
        pb.width() as usize,
        pb.height() as usize,
        pb.rowstride() as usize,
    );
    let bytes = pb.read_pixel_bytes();
    let mut out = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        let row = &bytes[y * stride..];
        out.extend_from_slice(&row[..w * 4]);
    }
    Picture {
        width: w as u32,
        height: h as u32,
        rgba: out,
    }
}

#[allow(deprecated)]
fn texture(pb: &Pixbuf) -> gdk::Texture {
    gdk::Texture::for_pixbuf(pb)
}

impl Previews {
    pub fn new() -> Rc<Previews> {
        let p = Rc::new(Previews::default());
        let (tx, rx) = async_channel::unbounded();
        *p.tx.borrow_mut() = Some(tx);
        let weak = Rc::downgrade(&p);
        glib::spawn_future_local(async move {
            while let Ok((url, link, got)) = rx.recv().await {
                let Some(me) = weak.upgrade() else { break };
                me.got(url, link, got);
            }
        });
        p
    }

    /// What is known of url: Some(result) when fetched (result None: nothing to show).
    pub fn cached(&self, url: &str, link: bool) -> Option<Option<Rc<Shown>>> {
        self.cache.borrow().get(&(url.to_string(), link)).cloned()
    }

    /// link: pages too (a card); else only pictures. done gets None when there is nothing to show.
    pub fn get(&self, url: &str, link: bool, done: impl FnOnce(Option<Rc<Shown>>) + 'static) {
        if let Some(hit) = self.cached(url, link) {
            glib::idle_add_local_once(move || done(hit));
            return;
        }
        let key = (url.to_string(), link);
        let mut waiting = self.waiting.borrow_mut();
        if let Some(w) = waiting.get_mut(&key) {
            w.push(Box::new(done));
            return;
        }
        waiting.insert(key, vec![Box::new(done)]);
        drop(waiting);
        if let Some((b, id)) = media_of(url) {
            media(b, &id, true);
            return;
        }
        if let Some(tx) = self.tx.borrow().clone() {
            let kind = if link {
                PreviewKind::Link
            } else {
                PreviewKind::Image
            };
            fetch_preview(url.to_string(), kind, Arc::new(ToMain(tx)));
        }
    }

    /// A Matrix message's small picture came (None: there is none).
    pub fn got_media(&self, url: &str, data: Option<Vec<u8>>) {
        let p = data.map(|d| Preview {
            kind: PreviewKind::Image,
            title: String::new(),
            description: String::new(),
            site: String::new(),
            image: Some(d),
        });
        self.got(url.to_string(), false, p);
    }

    fn got(&self, url: String, link: bool, p: Option<Preview>) {
        let shown = p.and_then(|p| {
            let pb = p.image.as_deref().and_then(pixbuf);
            let image_only = p.kind == PreviewKind::Image;
            if image_only && pb.is_none() {
                return None;
            }
            Some(Rc::new(Shown {
                image_only,
                title: p.title,
                description: p.description,
                site: p.site,
                texture: pb.as_ref().map(texture),
                picture: if image_only {
                    pb.as_ref().map(|pb| Arc::new(rgba(pb)))
                } else {
                    None
                },
            }))
        });
        let key = (url, link);
        self.cache.borrow_mut().insert(key.clone(), shown.clone());
        let mut order = self.order.borrow_mut();
        order.push(key.clone());
        if order.len() > CACHE {
            let old = order.remove(0);
            self.cache.borrow_mut().remove(&old);
        }
        drop(order);
        let waiting = self.waiting.borrow_mut().remove(&key).unwrap_or_default();
        for done in waiting {
            done(shown.clone());
        }
    }
}

const PIC_W: f64 = 360.0;
const PIC_H: f64 = 240.0;

/// Open a link: a Matrix message's file is fetched and opened.
pub fn open(w: &impl IsA<gtk::Widget>, url: &str) {
    if let Some((b, id)) = media_of(url) {
        media(b, &id, false);
        return;
    }
    let parent = w.root().and_downcast::<gtk::Window>();
    gtk::UriLauncher::new(url).launch(parent.as_ref(), gtk::gio::Cancellable::NONE, |_| {});
}

/// A picture, or a card with the page's title, summary and picture; a click opens the link.
pub fn widget(url: &str, s: &Shown) -> Option<gtk::Widget> {
    let btn = gtk::Button::builder()
        .tooltip_text(url)
        .halign(gtk::Align::Start)
        .margin_top(4)
        .margin_bottom(4)
        .build();
    btn.add_css_class("balloon-preview");
    let u = url.to_string();
    btn.connect_clicked(move |b| open(b, &u));
    if s.image_only {
        let tex = s.texture.as_ref()?;
        btn.add_css_class("flat");
        let (w, h) = (tex.width() as f64, tex.height() as f64);
        let k = (PIC_W / w).min(PIC_H / h).min(1.0);
        let pic = gtk::Picture::for_paintable(tex);
        pic.set_can_shrink(true);
        pic.set_content_fit(gtk::ContentFit::Cover);
        pic.set_size_request(((w * k) as i32).max(1), ((h * k) as i32).max(1));
        pic.add_css_class("balloon-preview-picture");
        btn.set_child(Some(&pic));
        return Some(btn.upcast());
    }
    btn.add_css_class("card");
    let bx = gtk::Box::builder()
        .spacing(12)
        .margin_top(8)
        .margin_bottom(8)
        .margin_start(8)
        .margin_end(12)
        .build();
    if let Some(tex) = &s.texture {
        let pic = gtk::Picture::for_paintable(tex);
        pic.set_content_fit(gtk::ContentFit::Cover);
        pic.set_size_request(96, 72);
        pic.set_valign(gtk::Align::Start);
        pic.add_css_class("balloon-preview-picture");
        bx.append(&pic);
    }
    let col = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(2)
        .valign(gtk::Align::Center)
        .build();
    let site = gtk::Label::builder()
        .label(&s.site)
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
    site.add_css_class("caption");
    site.add_css_class("dim-label");
    col.append(&site);
    let text = |t: &str, lines: i32, class: &str| {
        let l = gtk::Label::builder()
            .label(t)
            .xalign(0.0)
            .wrap(true)
            .lines(lines)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .max_width_chars(60)
            .width_chars(40)
            .build();
        l.add_css_class(class);
        l
    };
    if !s.title.is_empty() {
        col.append(&text(&s.title, 2, "heading"));
    }
    if !s.description.is_empty() {
        col.append(&text(&s.description, 3, "caption"));
    }
    bx.append(&col);
    btn.set_child(Some(&bx));
    Some(btn.upcast())
}
