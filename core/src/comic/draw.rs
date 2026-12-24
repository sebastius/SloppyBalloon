//! Draws comic panels (tiny-skia; the characters' SVG parts with resvg), in panel units
//! (PW x PH) scaled to the pixels asked for. As the Python renderer drew them with Cairo:
//! the background, the characters (auras first), the balloons in Comic Chat's manner
//! (CBWoodringNormal's wavy outline, CBWoodringThink's bubbles, AddArrow's tail), name tags
//! and the frame; title panels and shared pictures.

use std::collections::HashMap;
use std::f64::consts::PI;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use harfrust::GlyphId;
use harfrust::font::glyph::bitmap::{Origin, Pixels};
use harfrust::font::glyph::outline::{DrawMemory, DrawOptions, PathSink};
use resvg::tiny_skia::{
    self as sk, Color, FillRule, FilterQuality, LineCap, LineJoin, Mask, Paint, PathBuilder,
    Pixmap, PixmapPaint, Rect, Stroke, StrokeDash, Transform,
};
use resvg::usvg;

use super::art::{Character, Library, Part, Pose};
use super::engine::{ArtLibrary, Balloon, Panel};
use super::layout::{self as g, BPos, Layout, Rng, clamp};
use super::lettering::{Fonts, Style};

type Rgb = (f64, f64, f64);

/// The colours of a strip.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ComicTheme {
    pub ink: Vec<f64>,
    pub paper: Vec<f64>,
    pub tag: Vec<f64>,
    /// a dark strip: light ink on dark paper; the art's lightness turned around
    pub invert: bool,
}

/// The words a panel letters itself, in the app's language.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ComicWords {
    /// over the cast of a title panel
    pub starring: String,
    /// over a shared picture; {nick} is who shared it
    pub shares: String,
    pub loading: String,
    pub no_picture: String,
}

/// A shared picture for an image panel: its pixels (RGBA, not premultiplied).
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// The link of a whole balloon: this and its message's id. Not a link to follow: a message
/// to act on (answer, react to, change).
pub const MESSAGE_LINK: &str = "balloon-message:";

/// Where a link is in a drawn panel, in panel units (for clicks).
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct LinkArea {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub url: String,
}

/// A drawn panel: premultiplied BGRA (Cairo's ARGB32 on a little-endian machine), rows of
/// width * 4 bytes.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Drawing {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
    pub links: Vec<LinkArea>,
}

// a dark strip: how bright the negative line art is (0 = paper, 1 = ink), and how much colour
// backgrounds and the characters are dimmed
const DARK_LINES: f64 = 0.6;
const DARK_BG: f64 = 0.5;
const DARK_FIGURES: f64 = 0.92;

fn rgb(v: &[f64]) -> Rgb {
    (
        v.first().copied().unwrap_or(0.0),
        v.get(1).copied().unwrap_or(0.0),
        v.get(2).copied().unwrap_or(0.0),
    )
}

fn color(c: Rgb, a: f64) -> Color {
    Color::from_rgba(c.0 as f32, c.1 as f32, c.2 as f32, a as f32).unwrap_or(Color::BLACK)
}

/// a between b and c (t: 0 is b, 1 is c).
fn mix(b: Rgb, c: Rgb, t: f64) -> Rgb {
    (
        b.0 + (c.0 - b.0) * t,
        b.1 + (c.1 - b.1) * t,
        b.2 + (c.2 - b.2) * t,
    )
}

fn paint(c: Rgb) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(color(c, 1.0));
    p.anti_alias = true;
    p
}

// ------------------------------------------------------------------ the art, rasterised

fn svg_tree(path: &Path) -> Option<Arc<usvg::Tree>> {
    static TREES: OnceLock<Mutex<HashMap<PathBuf, Option<Arc<usvg::Tree>>>>> = OnceLock::new();
    let mut m = TREES
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    m.entry(path.to_path_buf())
        .or_insert_with(|| {
            let data = std::fs::read(path).ok()?;
            usvg::Tree::from_data(
                &data,
                &usvg::Options::default(),
                &usvg::Resolvers::default(),
            )
            .ok()
            .map(Arc::new)
        })
        .clone()
}

/// A part (or its aura) rendered at w x h device pixels (cached).
fn part_pixels(part: &Part, w: u32, h: u32, aura: bool) -> Option<Arc<Pixmap>> {
    type Cache = Mutex<HashMap<(PathBuf, u32, u32, bool), Option<Arc<Pixmap>>>>;
    static CACHE: OnceLock<Cache> = OnceLock::new();
    let key = (part.path.clone(), w, h, aura);
    let cache = CACHE.get_or_init(Default::default);
    if let Some(p) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return p.clone();
    }
    let path = if aura {
        let s = part.path.to_string_lossy();
        PathBuf::from(format!("{}_aura.svg", &s[..s.len() - 4]))
    } else {
        part.path.clone()
    };
    let px = (|| {
        let tree = svg_tree(&path)?;
        let mut pm = Pixmap::new(w.max(1), h.max(1))?;
        let size = tree.size();
        let t = Transform::from_scale(w as f32 / size.width(), h as f32 / size.height());
        resvg::render(&tree, t, &mut pm.as_mut());
        Some(Arc::new(pm))
    })();
    let mut c = cache.lock().unwrap_or_else(|e| e.into_inner());
    if c.len() > 600 {
        c.clear();
    }
    c.insert(key, px.clone());
    px
}

struct Background {
    pixmap: Pixmap,
    /// black-and-white line art (a dark strip prints it in negative)
    grey: bool,
}

fn background(path: &Path) -> Option<Arc<Background>> {
    static BGS: OnceLock<Mutex<HashMap<PathBuf, Option<Arc<Background>>>>> = OnceLock::new();
    let mut m = BGS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    m.entry(path.to_path_buf())
        .or_insert_with(|| {
            let pixmap = Pixmap::decode_png(&std::fs::read(path).ok()?).ok()?;
            let (w, h) = (pixmap.width() as usize, pixmap.height() as usize);
            let px = pixmap.pixels();
            let mut sat = 0u8;
            for y in (0..h).step_by(9) {
                for x in (0..w).step_by(9) {
                    let c = px[y * w + x].demultiply();
                    let (hi, lo) = (
                        c.red().max(c.green()).max(c.blue()),
                        c.red().min(c.green()).min(c.blue()),
                    );
                    sat = sat.max(hi - lo);
                }
            }
            Some(Arc::new(Background {
                pixmap,
                grey: sat < 24,
            }))
        })
        .clone()
}

/// Draw pose with its neutral box mapped to (x, y, w, h) in user space: first all auras, then
/// the parts, each rasterised at device resolution.
#[allow(clippy::too_many_arguments)]
fn draw_pose(
    pm: &mut Pixmap,
    t: Transform,
    pose: &Pose,
    bx: (f64, f64, f64, f64),
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    mirror: bool,
) {
    let (sx, sy) = (w / bx.2, h / bx.3);
    let k = (t.sx as f64).hypot(t.ky as f64).max(1e-9);
    let rects: Vec<(&Arc<Part>, f64, f64, f64, f64)> = pose
        .parts
        .iter()
        .map(|p| {
            let (mut l, mut r) = ((p.x - bx.0) * sx, (p.x + p.w - bx.0) * sx);
            if mirror {
                (l, r) = (w - r, w - l);
            }
            let (top, bot) = ((p.y - bx.1) * sy, (p.y + p.h - bx.1) * sy);
            (p, x + l, y + top, r - l, bot - top)
        })
        .collect();
    for aura in [true, false] {
        for (p, px, py, pw, ph) in &rects {
            let (dw, dh) = (
                (pw * k).round().max(1.0) as u32,
                (ph * k).round().max(1.0) as u32,
            );
            let Some(img) = part_pixels(p, dw, dh, aura) else {
                continue;
            };
            let mut tt = t
                .pre_translate(*px as f32, *py as f32)
                .pre_scale((pw / dw as f64) as f32, (ph / dh as f64) as f32);
            if mirror {
                tt = tt.pre_translate(dw as f32, 0.0).pre_scale(-1.0, 1.0);
            }
            let pp = PixmapPaint {
                quality: FilterQuality::Bilinear,
                ..PixmapPaint::default()
            };
            pm.draw_pixmap(0, 0, img.as_ref().as_ref(), &pp, tt, None);
        }
    }
}

// ------------------------------------------------------------------ shapes

/// Uniform cubic B-spline through the closed control polygon (CBeta in spline.cpp).
fn bspline(p: &[(f64, f64)], steps: usize) -> Vec<(f64, f64)> {
    let n = p.len();
    let mut out = Vec::with_capacity(n * steps);
    for i in 0..n {
        let (p0, p1, p2, p3) = (p[(i + n - 1) % n], p[i], p[(i + 1) % n], p[(i + 2) % n]);
        for k in 0..steps {
            let t = k as f64 / steps as f64;
            let (t2, t3) = (t * t, t * t * t);
            let b0 = (1.0 - t).powi(3) / 6.0;
            let b1 = (3.0 * t3 - 6.0 * t2 + 4.0) / 6.0;
            let b2 = (-3.0 * t3 + 3.0 * t2 + 3.0 * t + 1.0) / 6.0;
            let b3 = t3 / 6.0;
            out.push((
                b0 * p0.0 + b1 * p1.0 + b2 * p2.0 + b3 * p3.0,
                b0 * p0.1 + b1 * p1.1 + b2 * p2.1 + b3 * p3.1,
            ));
        }
    }
    out
}

/// Quadratic curve a -> b bulging sideways by bend.
fn arc_pts(a: (f64, f64), b: (f64, f64), bend: f64, steps: usize) -> Vec<(f64, f64)> {
    let (mx, my) = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let d = dx.hypot(dy).max(1.0);
    let c = (mx - dy / d * bend * 2.0, my + dx / d * bend * 2.0);
    (0..=steps)
        .map(|k| {
            let t = k as f64 / steps as f64;
            let u = 1.0 - t;
            (
                u * u * a.0 + 2.0 * u * t * c.0 + t * t * b.0,
                u * u * a.1 + 2.0 * u * t * c.1 + t * t * b.1,
            )
        })
        .collect()
}

fn poly(pts: &[(f64, f64)], close: bool) -> Option<sk::Path> {
    let mut pb = PathBuilder::new();
    let (x, y) = *pts.first()?;
    pb.move_to(x as f32, y as f32);
    for (x, y) in &pts[1..] {
        pb.line_to(*x as f32, *y as f32);
    }
    if close {
        pb.close();
    }
    pb.finish()
}

fn rect_path(x: f64, y: f64, w: f64, h: f64) -> Option<sk::Path> {
    Some(PathBuilder::from_rect(Rect::from_xywh(
        x as f32, y as f32, w as f32, h as f32,
    )?))
}

fn rounded_rect(x: f64, y: f64, w: f64, h: f64, r: f64) -> Option<sk::Path> {
    // as Cairo's arcs: four quarter circles
    let mut pb = PathBuilder::new();
    let arc = |pb: &mut PathBuilder, cx: f64, cy: f64, a0: f64, first: bool| {
        for k in 0..=8 {
            let a = a0 + PI / 2.0 * k as f64 / 8.0;
            let (px, py) = ((cx + r * a.cos()) as f32, (cy + r * a.sin()) as f32);
            if first && k == 0 {
                pb.move_to(px, py);
            } else {
                pb.line_to(px, py);
            }
        }
    };
    arc(&mut pb, x + w - r, y + r, -PI / 2.0, true);
    arc(&mut pb, x + w - r, y + h - r, 0.0, false);
    arc(&mut pb, x + r, y + h - r, PI / 2.0, false);
    arc(&mut pb, x + r, y + r, PI, false);
    pb.close();
    pb.finish()
}

fn stroke(width: f64) -> Stroke {
    Stroke {
        width: width as f32,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    }
}

// ------------------------------------------------------------------ the renderer

struct Canvas {
    pm: Pixmap,
    /// panel units -> pixels
    t: Transform,
    links: Vec<LinkArea>,
}

impl Canvas {
    fn fill(&mut self, path: Option<sk::Path>, c: Rgb) {
        if let Some(p) = path {
            self.pm
                .fill_path(&p, &paint(c), FillRule::Winding, self.t, None);
        }
    }
    fn fill_a(&mut self, path: Option<sk::Path>, c: Rgb, a: f64) {
        if let Some(p) = path {
            let mut pt = paint(c);
            pt.set_color(color(c, a));
            self.pm.fill_path(&p, &pt, FillRule::Winding, self.t, None);
        }
    }
    fn stroke(&mut self, path: Option<sk::Path>, c: Rgb, s: &Stroke) {
        if let Some(p) = path {
            self.pm.stroke_path(&p, &paint(c), s, self.t, None);
        }
    }
    fn paint_all(&mut self, c: Rgb) {
        self.fill(rect_path(0.0, 0.0, g::PW, g::PH), c);
    }
}

pub struct Renderer {
    pub art: Arc<ArtLibrary>,
    pub fonts: Fonts,
    pub background: String,
    pub ink: Rgb,
    pub paper: Rgb,
    pub tag: Rgb,
    pub hl: Rgb,
    pub invert: bool,
    pub name_tags: bool,
    pub words: ComicWords,
}

impl Renderer {
    fn lib(&self) -> &Library {
        &self.art.lib
    }

    fn layout(&self) -> Layout<'_> {
        Layout {
            fonts: &self.fonts,
            lib: self.lib(),
        }
    }

    /// One line of lettering with the top of its line box at y.
    fn letter(&self, cv: &mut Canvas, st: &Style, text: &str, x: f64, y: f64, c: Rgb) {
        let ink_h = st.size * 0.80; // cap height-ish: centred in the line box
        let base = y + (st.line_h - ink_h) / 2.0 + ink_h;
        let mut pt = paint(c);
        pt.anti_alias = true;
        for gl in st.glyphs(text) {
            let face = gl.face;
            let s = st.size / face.upem();
            let gid = GlyphId::new(gl.glyph);
            let gx = x + gl.x + gl.dx;
            let gy = base - gl.dy;
            // a colour emoji is a picture
            let ppem = (st.size * (cv.t.sy as f64).abs()).round().max(1.0) as f32;
            let font = face.font();
            if let Some(img) = font
                .bitmap_strikes()
                .select_bitmap(gid, Some(ppem.max(16.0)))
                && let Pixels::Png(png) = img.pixels()
                && let Ok(bm) = Pixmap::decode_png(png)
            {
                // outer bearings in font units, inner ones in pixels of the strike
                let kx = st.size / img.ppem_x() as f64;
                let ky = st.size / img.ppem_y() as f64;
                let top_px = match img.origin() {
                    Origin::TopLeft => img.inner_y_bearing(),
                    Origin::BottomLeft => img.inner_y_bearing() + img.height() as i32,
                };
                let left = gx + img.x_bearing() as f64 * s + img.inner_x_bearing() as f64 * kx;
                let top = gy - img.y_bearing() as f64 * s - top_px as f64 * ky;
                let tt = cv.t.pre_translate(left as f32, top as f32).pre_scale(
                    (img.width() as f64 * kx / bm.width() as f64) as f32,
                    (img.height() as f64 * ky / bm.height() as f64) as f32,
                );
                let pp = PixmapPaint {
                    quality: FilterQuality::Bilinear,
                    ..PixmapPaint::default()
                };
                cv.pm.draw_pixmap(0, 0, bm.as_ref(), &pp, tt, None);
                continue;
            }
            let mut pb = Outline(PathBuilder::new());
            let Some(outline) = font.outline_glyphs().get(gid) else {
                continue;
            };
            if outline
                .draw(&DrawOptions::new(), DrawMemory::Scratch, &mut pb)
                .is_err()
            {
                continue;
            }
            let Some(path) = pb.0.finish() else { continue };
            // a slanted face for an italic the font does not have (as fontconfig: 0.2)
            let slant = if st.italic && !face.is_italic() {
                0.2
            } else {
                0.0
            };
            let ft = Transform::from_row(
                s as f32,
                0.0,
                (slant * s) as f32,
                -s as f32,
                gx as f32,
                gy as f32,
            );
            cv.pm
                .fill_path(&path, &pt, FillRule::Winding, cv.t.pre_concat(ft), None);
        }
    }

    fn lines(&self, cv: &mut Canvas, b: &Balloon, x: f64, y: f64, w: f64, centred: bool) {
        let st = self.fonts.for_kind(&b.kind).clone();
        let mut y = y;
        if !b.quote.is_empty() {
            // the message answered, small and grey, cut to the balloon's width
            let sm = self.fonts.small.clone();
            let room = w - 8.0;
            let mut q = b.quote.clone();
            if sm.width(&q) > room {
                let mut c: Vec<char> = q.chars().collect();
                while !c.is_empty() && sm.width(&(c.iter().collect::<String>() + "…")) > room {
                    c.pop();
                }
                q = c.iter().collect::<String>() + "…";
            }
            let qx = if centred {
                x + (w - sm.width(&q)) / 2.0
            } else {
                x + 6.0
            };
            let grey = mix(self.ink, self.paper, 0.55);
            self.letter(cv, &sm, &q, qx, y, grey);
            y += sm.line_h;
        }
        let first = y;
        for t in &b.lines {
            let tw = st.width(t);
            let lx = if centred { x + (w - tw) / 2.0 } else { x + 6.0 };
            self.letter(cv, &st, t, lx, y, self.ink);
            for l in &b.links {
                let Some(i) = t.find(&l.label) else { continue };
                let (x0, lw) = (lx + st.width(&t[..i]), st.width(&l.label));
                let uy = y + st.line_h - 1.5;
                cv.stroke(
                    poly(&[(x0, uy), (x0 + lw, uy)], false),
                    self.ink,
                    &Stroke {
                        width: 0.8,
                        ..Stroke::default()
                    },
                );
                cv.links.push(LinkArea {
                    x: x0,
                    y,
                    w: lw,
                    h: st.line_h,
                    url: l.url.clone(),
                });
            }
            y += st.line_h;
        }
        if b.deleted {
            // scribbled out: a zigzag over each line
            let mut rnd = Rng::of(b.lines.len() as u64, b.w as usize, 11);
            let (x0, x1) = if centred {
                (x + (w - b.w) / 2.0, x + (w + b.w) / 2.0)
            } else {
                (x + 6.0, x + 6.0 + b.w)
            };
            let mut yy = first;
            for _ in &b.lines {
                let mut pts = Vec::new();
                let mut xx = x0;
                let mut up = true;
                while xx < x1 {
                    let j = rnd.draw() * 1.5;
                    pts.push((
                        xx,
                        if up {
                            yy + 2.0 + j
                        } else {
                            yy + st.line_h - 2.0 - j
                        },
                    ));
                    xx += 3.0 + rnd.draw() * 2.0;
                    up = !up;
                }
                pts.push((x1, yy + st.line_h / 2.0));
                cv.stroke(poly(&pts, false), self.ink, &stroke(1.1));
                yy += st.line_h;
            }
        }
    }

    /// The marks on a balloon: '*' when edited, reactions as stickers on its edge.
    fn marks(&self, cv: &mut Canvas, b: &Balloon, o: &BPos) {
        let sm = self.fonts.small.clone();
        if b.edited && !b.deleted {
            self.letter(cv, &sm, "*", o.x + o.w - 7.0, o.y + 1.0, self.ink);
        }
        if (b.reactions.is_empty() && b.thread.is_none()) || b.deleted {
            return;
        }
        let h = sm.line_h + 1.0;
        // the reactions, then the thread's sticker (which opens it)
        let mut stickers: Vec<(&str, Option<&str>)> =
            b.reactions.iter().map(|r| (r.as_str(), None)).collect();
        if let Some(t) = &b.thread {
            stickers.push((t.label.as_str(), Some(t.url.as_str())));
        }
        let widths: Vec<f64> = stickers.iter().map(|(r, _)| sm.width(r) + 6.0).collect();
        let total: f64 = widths.iter().sum::<f64>() + 2.0 * (widths.len() as f64 - 1.0);
        let mut x = clamp(
            o.x + o.w - total + 4.0,
            g::BORDER + 1.0,
            g::PW - g::BORDER - 1.0 - total,
        );
        let y = o.y + o.h - h / 2.0;
        for ((r, url), w) in stickers.into_iter().zip(widths) {
            cv.fill(rounded_rect(x, y, w, h, h / 2.0), self.paper);
            cv.stroke(rounded_rect(x, y, w, h, h / 2.0), self.ink, &stroke(0.6));
            self.letter(cv, &sm, r, x + 3.0, y + 0.5, self.ink);
            if let Some(url) = url {
                cv.links.push(LinkArea {
                    x,
                    y,
                    w,
                    h,
                    url: url.to_string(),
                });
            }
            x += w + 2.0;
        }
    }

    /// CBWoodringNormal::CreateBalloonSpline: corners of the text lines pushed out by a random
    /// border, small waves between, smoothed by a B-spline.
    #[allow(clippy::needless_range_loop)]
    fn outline(&self, b: &Balloon, o: &BPos, rnd: &mut Rng) -> Vec<(f64, f64)> {
        let st = self.fonts.for_kind(&b.kind);
        let cx = o.x + o.w / 2.0;
        // the rows inside: (width, height); an answer's quote is a small first row, and a
        // scribbled-out balloon keeps its width
        let mut rows: Vec<(f64, f64)> = Vec::new();
        if !b.quote.is_empty() {
            let sm = &self.fonts.small;
            rows.push(((sm.width(&b.quote)).min(o.w - 8.0), sm.line_h));
        }
        for t in &b.lines {
            rows.push((if b.deleted { b.w } else { st.width(t) }, st.line_h));
        }
        let n = rows.len();
        let (mut l, mut r) = (Vec::new(), Vec::new());
        for (w, _) in &rows {
            l.push(cx - w / 2.0 - 7.0 - rnd.draw() * 1.5);
            r.push(cx + w / 2.0 + 7.0 + rnd.draw() * 1.5);
        }
        let (mut l2, mut r2) = (l.clone(), r.clone());
        for i in 0..n {
            if i > 0 {
                l2[i] = l2[i].min(l[i - 1]);
                r2[i] = r2[i].max(r[i - 1]);
            }
            if i + 1 < n {
                l2[i] = l2[i].min(l[i + 1]);
                r2[i] = r2[i].max(r[i + 1]);
            }
        }
        let ty = o.y + g::BAL_PAD_Y;
        // where each row starts, and the end of the last
        let mut at = vec![ty];
        for (_, h) in &rows {
            at.push(at[at.len() - 1] + h);
        }
        let (top, bot) = (ty - 4.5, at[n] + 3.5);
        let mut ctrl = Vec::new();
        for i in 0..n {
            ctrl.push((l2[i], if i == 0 { top } else { at[i] }));
            ctrl.push((l2[i], if i == n - 1 { bot } else { at[i + 1] }));
        }
        for i in (0..n).rev() {
            ctrl.push((r2[i], if i == n - 1 { bot } else { at[i + 1] }));
            ctrl.push((r2[i], if i == 0 { top } else { at[i] }));
        }
        let mut full = Vec::new();
        let k = ctrl.len();
        for i in 0..k {
            let (a, c) = (ctrl[i], ctrl[(i + 1) % k]);
            full.push(a);
            let d = (c.0 - a.0).hypot(c.1 - a.1);
            let waves = (d / 10.0) as usize;
            for j in 1..=waves {
                let t = j as f64 / (waves + 1) as f64;
                let sgn = if j & 1 == 1 { 1.2 } else { 0.0 };
                let (nx, ny) = ((c.1 - a.1) / d, -(c.0 - a.0) / d);
                full.push((
                    a.0 + (c.0 - a.0) * t - nx * sgn,
                    a.1 + (c.1 - a.1) * t - ny * sgn,
                ));
            }
        }
        bspline(&full, 6)
    }

    fn balloon(&self, cv: &mut Canvas, p: &Panel, b: &Balloon, idx: usize, o: &BPos) {
        let mut rnd = Rng::of(p.seq, idx, 7);
        let fill = if b.hl { self.hl } else { self.paper };
        if b.kind == "caption" || b.kind == "action" {
            // CBWoodringBox: a plain box, text left-aligned
            cv.fill(rect_path(o.x, o.y, o.w, o.h), fill);
            cv.stroke(rect_path(o.x, o.y, o.w, o.h), self.ink, &stroke(0.9));
            self.lines(cv, b, o.x, o.y + 3.0, o.w, false);
            return;
        }
        let curve = self.outline(b, o, &mut rnd);
        let speaker = Layout::has_tail(p, b);
        let lw = 0.9;
        if b.kind == "think" || !speaker {
            cv.fill(poly(&curve, true), fill);
            cv.stroke(poly(&curve, true), self.ink, &stroke(lw));
            self.lines(cv, b, o.x, o.y + g::BAL_PAD_Y, o.w, true);
            if !speaker {
                return;
            }
            // CBWoodringThink::Draw: bubbles from the head up to the balloon, widening
            let (ex, ey) = (o.x + o.w / 2.0, o.y + o.h - 1.0);
            let dy = o.ty - ey;
            let (bh, gap, end_w) = (4.8, 3.2, 12.8);
            let nb = ((dy + gap) / (bh + gap)) as i64;
            if nb <= 0 {
                return;
            }
            let (mut vx, mut vy) = (ex - o.tx, ey - o.ty);
            let d = vx.hypot(vy);
            vx /= d;
            vy /= d;
            let nbf = nb as f64;
            let spacing = if nb > 1 {
                (d - bh * nbf) / (nbf - 1.0)
            } else {
                0.0
            };
            let wd = if nb > 1 {
                (end_w - bh) / (2.0 * (nbf - 1.0))
            } else {
                0.0
            };
            let mut wa = 0.0;
            let (mut cx, mut cy) = (o.tx + vx * bh / 2.0, o.ty + vy * bh / 2.0);
            for _ in 0..nb {
                let (rx, ry) = (bh / 2.0 + wa, bh / 2.0);
                let oval = Rect::from_xywh(
                    (cx - rx) as f32,
                    (cy - ry) as f32,
                    (2.0 * rx) as f32,
                    (2.0 * ry) as f32,
                )
                .and_then(PathBuilder::from_oval);
                cv.fill(oval.clone(), fill);
                cv.stroke(oval, self.ink, &stroke(lw * 0.9));
                cx += vx * (bh + spacing);
                cy += vy * (bh + spacing);
                wa += wd;
            }
            return;
        }
        // tail: leaves the balloon bottom near the speaker (AddArrow)
        let xb = o.xb;
        let yb = curve
            .iter()
            .filter(|q| (q.0 - xb).abs() < 1.5)
            .map(|q| q.1)
            .fold(None, |m: Option<f64>, v| Some(m.map_or(v, |m| m.max(v))))
            .unwrap_or(o.y + o.h);
        let tip_y = o.ty.max(yb + 3.0);
        let hw = if o.connector { 3.5 } else { 4.5 };
        let length = (o.tx - xb).hypot(tip_y - yb);
        let bend = 0.05 * length * if o.tx > xb { 1.0 } else { -1.0 };
        let left = arc_pts((xb - hw, yb - 3.0), (o.tx, tip_y), bend, 14);
        let right = arc_pts((o.tx, tip_y), (xb + hw, yb - 3.0), -bend, 14);
        let mut tail = left.clone();
        tail.extend_from_slice(&right[1..]);
        let mut st = stroke(lw);
        if b.kind == "whisper" {
            st.dash = StrokeDash::new(vec![2.2, 1.8], 0.0);
        }
        // outline of balloon and tail, then their insides on top: the joint opens
        cv.fill(poly(&curve, true), fill);
        cv.fill(poly(&tail, true), fill);
        cv.stroke(poly(&curve, true), self.ink, &st);
        cv.stroke(poly(&left, false), self.ink, &st);
        cv.stroke(poly(&right, false), self.ink, &st);
        let nl = left.len();
        let inner: Vec<(f64, f64)> = tail
            .iter()
            .enumerate()
            .map(|(i, (x, y))| (x + if i < nl { 0.8 } else { -0.8 }, *y))
            .collect();
        let mut keep: Vec<(f64, f64)> = inner[..nl - 1].to_vec();
        keep.extend_from_slice(&inner[nl + 1..]);
        cv.fill(poly(&keep, true), fill);
        self.lines(cv, b, o.x, o.y + g::BAL_PAD_Y, o.w, true);
    }

    fn name_tag(&self, cv: &mut Canvas, nick: &str, cx: f64) {
        let st = self.fonts.small.clone();
        let w = st.width(nick) + 6.0;
        let x = clamp(cx - w / 2.0, g::BORDER + 1.0, g::PW - g::BORDER - 1.0 - w);
        let h = st.line_h + 1.0;
        let y = g::PH - g::BORDER - h - 1.0;
        cv.fill_a(rounded_rect(x, y, w, h, 3.0), self.paper, 0.92);
        cv.stroke(
            rounded_rect(x, y, w, h, 3.0),
            self.tag,
            &Stroke {
                width: 0.6,
                ..Stroke::default()
            },
        );
        self.letter(cv, &st, nick, x + 3.0, y + 0.5, self.ink);
    }

    fn draw_background(&self, pm: &mut Pixmap, t: Transform, zoom: f64) {
        let Some(path) = self
            .lib()
            .backgrounds
            .iter()
            .find(|b| b.0 == self.background)
            .map(|b| b.1.clone())
        else {
            return;
        };
        let Some(bg) = background(&path) else { return };
        let (sw, sh) = (bg.pixmap.width() as f64, bg.pixmap.height() as f64);
        let z = zoom.max(1.0);
        let fixed = g::PH - g::MAX_BODY_H; // this row stays put while zooming (AdjustArtToCoord)
        let k = (g::PW / sw).max(g::PH / sh); // cover the panel, bottom and centre kept
        let (ox, oy) = ((g::PW - sw * k) / 2.0, g::PH - sh * k);
        let tt = t
            .pre_translate((g::PW / 2.0) as f32, fixed as f32)
            .pre_scale(z as f32, z as f32)
            .pre_translate((-g::PW / 2.0) as f32, -fixed as f32)
            .pre_translate(ox as f32, oy as f32)
            .pre_scale(k as f32, k as f32);
        let pp = PixmapPaint {
            quality: FilterQuality::Bilinear,
            ..PixmapPaint::default()
        };
        pm.draw_pixmap(0, 0, bg.pixmap.as_ref(), &pp, tt, None);
    }

    fn background_is_grey(&self) -> bool {
        self.lib()
            .backgrounds
            .iter()
            .find(|b| b.0 == self.background)
            .and_then(|b| background(&b.1))
            .is_none_or(|b| b.grey)
    }

    fn draw_icon(&self, cv: &mut Canvas, look: &str, x: f64, y: f64, size: f64) {
        let Some(ch) = self.lib().char(look) else {
            return;
        };
        let mut clip = Mask::new(cv.pm.width(), cv.pm.height());
        if let (Some(m), Some(r)) = (clip.as_mut(), rect_path(x, y, size, size)) {
            m.fill_path(&r, FillRule::Winding, true, cv.t);
        }
        cv.fill(rect_path(x, y, size, size), self.paper);
        let mut layer = Pixmap::new(cv.pm.width(), cv.pm.height());
        if let Some(layer) = layer.as_mut() {
            icon_pose(&ch, layer, cv.t, x, y, size);
            if let Some(m) = &clip {
                layer.apply_mask(m);
            }
            cv.pm.draw_pixmap(
                0,
                0,
                layer.as_ref(),
                &PixmapPaint::default(),
                Transform::identity(),
                None,
            );
        }
        cv.stroke(
            rect_path(x, y, size, size),
            self.ink,
            &Stroke {
                width: 0.8,
                ..Stroke::default()
            },
        );
    }

    fn draw_title(&self, cv: &mut Canvas, p: &Panel) {
        cv.paint_all(self.paper);
        let f = &self.fonts;
        let mut y = 18.0;
        self.letter(
            cv,
            &f.title,
            &p.title,
            (g::PW - f.title.width(&p.title)) / 2.0,
            y,
            self.ink,
        );
        y += f.title.line_h + 10.0;
        let star = &self.words.starring;
        self.letter(
            cv,
            &f.star,
            star,
            (g::PW - f.star.width(star)) / 2.0,
            y,
            self.ink,
        );
        y += f.star.line_h + 8.0;
        let (icon, row) = (22.0, 25.0);
        let max_w = p
            .stars
            .iter()
            .map(|s| f.star.width(&s.nick))
            .fold(0.0, f64::max);
        let x0 = ((g::PW - (icon + 6.0 + max_w)) / 2.0).max(6.0);
        for s in &p.stars {
            if y + row > g::PH - 4.0 {
                break;
            }
            self.draw_icon(cv, &s.look, x0, y, icon);
            self.letter(
                cv,
                &f.star,
                &s.nick,
                x0 + icon + 6.0,
                y + (icon - f.star.line_h) / 2.0,
                self.ink,
            );
            y += row;
        }
    }

    fn draw_image(&self, cv: &mut Canvas, p: &Panel, picture: Option<&Picture>, loading: bool) {
        cv.paint_all(self.paper);
        let st = self.fonts.balloon.clone();
        let cap = self.words.shares.replace("{nick}", &p.nick).to_uppercase();
        let cap_h = st.line_h + 8.0;
        let bx = (
            g::BORDER + 6.0,
            cap_h + 6.0,
            g::PW - 2.0 * g::BORDER - 12.0,
            g::PH - cap_h - 6.0 - g::BORDER - 6.0,
        );
        let pic = picture.and_then(|pc| {
            let mut data = pc.rgba.clone();
            for px in data.as_chunks_mut::<4>().0 {
                let a = px[3] as u16;
                for c in &mut px[..3] {
                    *c = ((*c as u16 * a + 127) / 255) as u8;
                }
            }
            Pixmap::from_vec(data, sk::IntSize::from_wh(pc.width, pc.height)?)
        });
        if let Some(pb) = pic {
            let (iw, ih) = (pb.width() as f64, pb.height() as f64);
            let k = (bx.2 / iw).min(bx.3 / ih);
            let (w, h) = (iw * k, ih * k);
            let (x, y) = (bx.0 + (bx.2 - w) / 2.0, bx.1 + (bx.3 - h) / 2.0);
            let tt =
                cv.t.pre_translate(x as f32, y as f32)
                    .pre_scale(k as f32, k as f32);
            let pp = PixmapPaint {
                quality: FilterQuality::Bicubic,
                ..PixmapPaint::default()
            };
            cv.pm.draw_pixmap(0, 0, pb.as_ref(), &pp, tt, None);
            cv.stroke(
                rect_path(x, y, w, h),
                self.ink,
                &Stroke {
                    width: 1.0,
                    ..Stroke::default()
                },
            );
            cv.links.push(LinkArea {
                x,
                y,
                w,
                h,
                url: p.url.clone(),
            });
        } else {
            let msg = if loading {
                &self.words.loading
            } else {
                &self.words.no_picture
            }
            .to_uppercase();
            let mut s = Stroke {
                width: 1.0,
                ..Stroke::default()
            };
            s.dash = StrokeDash::new(vec![4.0, 3.0], 0.0);
            cv.stroke(rect_path(bx.0, bx.1, bx.2, bx.3), self.tag, &s);
            if !msg.is_empty() {
                self.letter(
                    cv,
                    &st,
                    &msg,
                    bx.0 + (bx.2 - st.width(&msg)) / 2.0,
                    bx.1 + bx.3 / 2.0 - st.line_h / 2.0,
                    self.tag,
                );
            }
            cv.links.push(LinkArea {
                x: bx.0,
                y: bx.1,
                w: bx.2,
                h: bx.3,
                url: p.url.clone(),
            });
        }
        // the caption box, as Comic Chat letters narration
        let w = (st.width(&cap) + 12.0).min(g::PW - 2.0 * g::BORDER - 8.0);
        cv.fill(
            rect_path(g::BORDER + 4.0, g::BORDER + 4.0, w, cap_h - 4.0),
            self.paper,
        );
        cv.stroke(
            rect_path(g::BORDER + 4.0, g::BORDER + 4.0, w, cap_h - 4.0),
            self.ink,
            &Stroke {
                width: 1.0,
                ..Stroke::default()
            },
        );
        self.letter(cv, &st, &cap, g::BORDER + 10.0, g::BORDER + 6.0, self.ink);
    }

    fn frame(&self, cv: &mut Canvas) {
        let b = g::BORDER;
        cv.stroke(
            rect_path(b / 2.0, b / 2.0, g::PW - b, g::PH - b),
            self.ink,
            &Stroke {
                width: b as f32,
                ..Stroke::default()
            },
        );
    }

    /// p drawn at width x height pixels.
    pub fn draw(
        &self,
        p: &Panel,
        width: u32,
        height: u32,
        picture: Option<&Picture>,
        loading: bool,
    ) -> Option<Drawing> {
        let pm = Pixmap::new(width.max(1), height.max(1))?;
        let t = Transform::from_scale(
            (width as f64 / g::PW) as f32,
            (height as f64 / g::PH) as f32,
        );
        let mut cv = Canvas {
            pm,
            t,
            links: Vec::new(),
        };
        match p.kind.as_str() {
            "title" => self.draw_title(&mut cv, p),
            "image" => {
                self.draw_image(&mut cv, p, picture, loading);
                self.frame(&mut cv);
            }
            _ => {
                self.draw_normal(&mut cv, p);
                self.frame(&mut cv);
            }
        }
        Some(cv.into_drawing())
    }

    fn draw_normal(&self, cv: &mut Canvas, p: &Panel) {
        let lay = self.layout();
        let (placed, zoom) = lay.layout(p);
        let (w, h) = (cv.pm.width(), cv.pm.height());
        if !self.invert {
            cv.paint_all((1.0, 1.0, 1.0));
            self.draw_background(&mut cv.pm, cv.t, zoom);
            for q in &placed {
                draw_pose(
                    &mut cv.pm,
                    cv.t,
                    &q.pose,
                    q.pose.bx,
                    q.x,
                    q.y,
                    q.w,
                    q.h,
                    q.f < 0,
                );
            }
            tone(&mut cv.pm, self.ink, self.paper);
        } else {
            // a dark strip: line-art backgrounds in negative, colour ones dimmed; the characters
            // keep their colours (a negative face looks wrong), only dimmed
            if let Some(mut bgl) = Pixmap::new(w, h) {
                bgl.fill(Color::WHITE);
                self.draw_background(&mut bgl, cv.t, zoom);
                if self.background_is_grey() {
                    each(&mut bgl, |c, _| 1.0 - c);
                    let lines = (
                        self.paper.0 + (self.ink.0 - self.paper.0) * DARK_LINES,
                        self.paper.1 + (self.ink.1 - self.paper.1) * DARK_LINES,
                        self.paper.2 + (self.ink.2 - self.paper.2) * DARK_LINES,
                    );
                    tone(&mut bgl, self.paper, lines);
                } else {
                    let m = [
                        self.ink.0 * DARK_BG,
                        self.ink.1 * DARK_BG,
                        self.ink.2 * DARK_BG,
                    ];
                    each(&mut bgl, |c, i| c * m[i]);
                }
                cv.pm.draw_pixmap(
                    0,
                    0,
                    bgl.as_ref(),
                    &PixmapPaint::default(),
                    Transform::identity(),
                    None,
                );
            }
            if let Some(mut fig) = Pixmap::new(w, h) {
                for q in &placed {
                    draw_pose(
                        &mut fig,
                        cv.t,
                        &q.pose,
                        q.pose.bx,
                        q.x,
                        q.y,
                        q.w,
                        q.h,
                        q.f < 0,
                    );
                }
                // multiply by the dimming colour where the figures are (Cairo's mask)
                let s = [
                    self.ink.0 * DARK_FIGURES,
                    self.ink.1 * DARK_FIGURES,
                    self.ink.2 * DARK_FIGURES,
                ];
                for px in fig.data_mut().as_chunks_mut::<4>().0 {
                    let a = px[3] as f64 / 255.0;
                    if a == 0.0 {
                        continue;
                    }
                    for i in 0..3 {
                        let d = px[i] as f64 / 255.0;
                        let op = s[i] * d + s[i] * (1.0 - a);
                        px[i] = ((a * op + (1.0 - a) * d) * 255.0).round().clamp(0.0, 255.0) as u8;
                    }
                    px[3] = ((a + (1.0 - a) * a) * 255.0).round().clamp(0.0, 255.0) as u8;
                }
                cv.pm.draw_pixmap(
                    0,
                    0,
                    fig.as_ref(),
                    &PixmapPaint::default(),
                    Transform::identity(),
                    None,
                );
            }
        }
        let (_, pos) = lay.place_balloons(p, &placed);
        for (i, b) in p.balloons.iter().enumerate() {
            if let Some(o) = pos.get(i) {
                self.balloon(cv, p, b, i, o);
                self.marks(cv, b, o);
            }
        }
        // whole balloons last, so the links in them come first: a message to act on
        for (i, b) in p.balloons.iter().enumerate() {
            if let Some(o) = pos.get(i)
                && !b.msgid.is_empty()
            {
                cv.links.push(LinkArea {
                    x: o.x,
                    y: o.y,
                    w: o.w,
                    h: o.h,
                    url: format!("{MESSAGE_LINK}{}", b.msgid),
                });
            }
        }
        if self.name_tags {
            for (a, q) in p.actors.iter().zip(&placed) {
                self.name_tag(cv, &a.nick, q.x + q.w / 2.0);
            }
        }
    }

    /// A character's face (or head and shoulders) in a box of size at (x, y), in a canvas of
    /// width x height pixels whose units are scale pixels.
    pub fn icon(&self, look: &str, width: u32, height: u32, scale: f64) -> Option<Drawing> {
        let pm = Pixmap::new(width.max(1), height.max(1))?;
        let t = Transform::from_scale(scale as f32, scale as f32);
        let mut cv = Canvas {
            pm,
            t,
            links: Vec::new(),
        };
        let size = (width as f64 / scale).min(height as f64 / scale) - 1.0;
        self.draw_icon(&mut cv, look, 0.5, 0.5, size);
        Some(cv.into_drawing())
    }
}

impl Canvas {
    fn into_drawing(self) -> Drawing {
        let (width, height) = (self.pm.width(), self.pm.height());
        let mut bgra = self.pm.take();
        for px in bgra.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
        }
        Drawing {
            width,
            height,
            bgra,
            links: self.links,
        }
    }
}

/// The head and shoulders of a simple character, or the neutral face of a composed one.
fn icon_pose(ch: &Character, pm: &mut Pixmap, t: Transform, x: f64, y: f64, size: f64) {
    match ch.neutral_face() {
        Some(face) if !ch.simple => {
            let k = size / face.w.max(face.h);
            let pose = Pose {
                parts: vec![face.clone()],
                face_x: face.fx,
                head_y: face.hy,
                bx: (face.x, face.y, face.w, face.h),
            };
            draw_pose(
                pm,
                t,
                &pose,
                pose.bx,
                x + (size - face.w * k) / 2.0,
                y + (size - face.h * k) / 2.0,
                face.w * k,
                face.h * k,
                false,
            );
        }
        _ => {
            let pose = ch.resolve("neutral", "none", false);
            let bx = ch.bx;
            let hh = (pose.head_y - bx.1).max(10.0) * 1.25;
            let k = size / hh;
            draw_pose(
                pm,
                t,
                &pose,
                bx,
                x + size / 2.0 - (pose.face_x - bx.0) * k,
                y + 1.0,
                bx.2 * k,
                bx.3 * k,
                false,
            );
        }
    }
}

/// Each colour channel of every pixel through f (on opaque pixels; premultiplied stays so).
#[allow(clippy::needless_range_loop)]
fn each(pm: &mut Pixmap, f: impl Fn(f64, usize) -> f64) {
    for px in pm.data_mut().as_chunks_mut::<4>().0 {
        let a = px[3] as f64 / 255.0;
        for i in 0..3 {
            let c = px[i] as f64 / 255.0;
            // Cairo's operators on premultiplied colour: for an opaque pixel, the colour itself
            let v = if a >= 1.0 {
                f(c, i)
            } else {
                f(c, i) * a + c * (1.0 - a)
            };
            px[i] = (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    }
}

/// Print what is drawn with this ink on this paper: v -> lo + v * (hi - lo), per channel
/// (a multiply, then a screen, as the Python renderer did it with Cairo).
fn tone(pm: &mut Pixmap, lo: Rgb, hi: Rgb) {
    if lo == (0.0, 0.0, 0.0) && hi == (1.0, 1.0, 1.0) {
        return;
    }
    let lo = [lo.0, lo.1, lo.2];
    let hi = [hi.0, hi.1, hi.2];
    let m: Vec<f64> = (0..3)
        .map(|i| {
            if lo[i] < 1.0 {
                ((hi[i] - lo[i]) / (1.0 - lo[i])).clamp(0.0, 1.0)
            } else {
                1.0
            }
        })
        .collect();
    each(pm, |c, i| {
        let v = c * m[i];
        v + lo[i] - v * lo[i]
    });
}

/// Glyph outlines into a tiny-skia path.
struct Outline(PathBuilder);

impl PathSink for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to(x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to(x, y);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.0.quad_to(x1, y1, x, y);
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.0.cubic_to(x1, y1, x2, y2, x, y);
    }
    fn close(&mut self) {
        self.0.close();
    }
}

// ------------------------------------------------------------------ for the apps

/// Draws panels and portraits for one strip's settings.
#[derive(uniffi::Object)]
pub struct ComicRenderer {
    r: Renderer,
}

#[uniffi::export]
impl ComicRenderer {
    #[uniffi::constructor]
    pub fn new(
        art: Arc<ArtLibrary>,
        font: String,
        size: f64,
        theme: ComicTheme,
        background: Option<String>,
        name_tags: bool,
        words: ComicWords,
    ) -> Arc<Self> {
        let (ink, paper, tag) = (rgb(&theme.ink), rgb(&theme.paper), rgb(&theme.tag));
        // balloons that mention you: the paper tinted yellow, like a highlighter
        let k = if theme.invert { 0.28 } else { 0.45 };
        let hl = (
            paper.0 + (1.0 - paper.0) * k,
            paper.1 + (0.86 - paper.1) * k,
            paper.2 + (0.25 - paper.2) * k,
        );
        let background = background.unwrap_or_else(|| art.lib.default_background.clone());
        Arc::new(ComicRenderer {
            r: Renderer {
                art,
                fonts: Fonts::family(&font, size),
                background,
                ink,
                paper,
                tag,
                hl,
                invert: theme.invert,
                name_tags,
                words,
            },
        })
    }

    /// A panel at width x height pixels. For an image panel: its picture, or none (yet:
    /// loading).
    pub fn panel(
        &self,
        panel: Panel,
        width: u32,
        height: u32,
        picture: Option<Picture>,
        loading: bool,
    ) -> Option<Drawing> {
        self.r
            .draw(&panel, width, height, picture.as_ref(), loading)
    }

    /// A character's portrait in a width x height pixel box (scale: pixels per unit).
    pub fn portrait(&self, look: String, width: u32, height: u32, scale: f64) -> Option<Drawing> {
        self.r.icon(&look, width, height, scale)
    }
}
