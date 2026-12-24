//! Lettering: Comic Relief (SIL OFL) or a system font, measured by shaping it (harfrust,
//! HarfBuzz's way), unhinted, in panel units: a line is as wide at every zoom, and as wide as
//! Pango measures it. What the font lacks (emoji) is measured in a fallback font.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use harfrust::font::attribute::Style as FontStyle;
use harfrust::font::{Font, Variation};
use harfrust::Tag;

/// A cache of faces, kept for good.
type Faces<K> = OnceLock<Mutex<HashMap<K, Option<&'static Face>>>>;
type Families = OnceLock<Mutex<HashMap<String, (&'static Face, &'static Face, &'static Face)>>>;

static REGULAR: &[u8] = include_bytes!("../../../data/fonts/ComicRelief-Regular.ttf");
static BOLD: &[u8] = include_bytes!("../../../data/fonts/ComicRelief-Bold.ttf");

/// A font, ready to shape with.
pub struct Face {
    font: Font,
    upem: f64,
}

impl Face {
    fn new(data: &'static [u8], index: u32) -> Option<Face> {
        let font = Font::new(data, index)?;
        let upem = font.units_per_em() as f64;
        Some(Face { font, upem })
    }

    fn has(&self, c: char) -> bool {
        self.font.charmap().map_unicode(c).is_some()
    }

    /// The glyphs of one run, shaped (HarfBuzz's way), in font units.
    fn shape(&self, text: &str) -> harfrust::Buffer {
        let mut buf = harfrust::Buffer::new();
        buf.push_str(text);
        buf.guess_segment_properties();
        let shaper = harfrust::ShaperFont::new(&self.font);
        // the OpenType shaper can shape any font; an error leaves the run empty
        let _ = harfrust::shape(&shaper, &mut buf, harfrust::ShapeOptions::new());
        buf
    }

    /// The advance of one run at size, as Pango has it: every advance rounded to its units (1/1024).
    fn run(&self, text: &str, size: f64) -> f64 {
        let out = self.shape(text);
        // as HarfBuzz under Pango: scaled to Pango units (1/1024) in 16.16 fixed point
        let scale = (size * 1024.0) as i64;
        let mult = (scale << 16) / self.upem as i64;
        let units: i64 = out
            .glyph_positions()
            .iter()
            .map(|p| (p.x_advance as i64 * mult + 32768) >> 16)
            .sum();
        units as f64 / 1024.0
    }

    pub fn font(&self) -> &Font {
        &self.font
    }

    /// The glyphs of one run at size: (glyph, x, x offset, y offset), in the units of size,
    /// placed as run() measures.
    fn place(&self, text: &str, size: f64) -> (Vec<(u32, f64, f64, f64)>, f64) {
        let out = self.shape(text);
        let scale = (size * 1024.0) as i64;
        let mult = (scale << 16) / self.upem as i64;
        let units = |v: i32| ((v as i64 * mult + 32768) >> 16) as f64 / 1024.0;
        let mut x = 0.0;
        let mut glyphs = Vec::new();
        for (info, pos) in out.glyph_infos().iter().zip(out.glyph_positions()) {
            glyphs.push((info.glyph_id, x, units(pos.x_offset), units(pos.y_offset)));
            x += units(pos.x_advance);
        }
        (glyphs, x)
    }

    pub fn upem(&self) -> f64 {
        self.upem
    }

    /// An italic face of its own (not one to slant).
    pub fn is_italic(&self) -> bool {
        !matches!(self.font.default_attributes().style, FontStyle::Normal)
    }
}

/// A glyph to draw: its face, id, and where (x from the start of the line, offsets up).
pub struct Placed {
    pub face: &'static Face,
    pub glyph: u32,
    pub x: f64,
    pub dx: f64,
    pub dy: f64,
}

fn leak<T>(x: T) -> &'static T {
    Box::leak(Box::new(x))
}

/// The system's fonts (for other families, and for what a font lacks, such as emoji).
fn system() -> &'static fontdb::Database {
    static DB: OnceLock<fontdb::Database> = OnceLock::new();
    DB.get_or_init(|| {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        db
    })
}

/// A system font, at weight (a variable font is set to it; e.g. 700 for bold).
fn load_at(id: fontdb::ID, weight: u16) -> Option<&'static Face> {
    static LOADED: Faces<(fontdb::ID, u16)> = OnceLock::new();
    let mut m = LOADED
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some(f) = m.get(&(id, weight)) {
        return *f;
    }
    let f = system()
        .with_face_data(id, |data, index| {
            let data: &'static [u8] = Box::leak(data.to_vec().into_boxed_slice());
            let mut f = Face::new(data, index)?;
            let wght = Tag::new(b"wght");
            if let Some(axis) = f.font.axes().get_by_tag(wght) {
                let value = (weight as f32).clamp(axis.min_value(), axis.max_value());
                f.font = f
                    .font
                    .instance_builder()
                    .variations([Variation::new(wght, value)])
                    .build();
            }
            Some(f)
        })
        .flatten()
        .map(leak);
    m.insert((id, weight), f);
    f
}

/// Whether c is shown as an emoji by itself (Unicode's Emoji_Presentation, near enough).
fn emoji_presentation(c: char) -> bool {
    let u = c as u32;
    (0x1F000..=0x1FAFF).contains(&u) && !(0x1F100..=0x1F1E5).contains(&u)
        || matches!(
            u,
            0x231A..=0x231B | 0x23E9..=0x23EC | 0x23F0 | 0x23F3 | 0x25FD..=0x25FE | 0x2614..=0x2615
                | 0x2648..=0x2653 | 0x267F | 0x2693 | 0x26A1 | 0x26AA..=0x26AB | 0x26BD..=0x26BE
                | 0x26C4..=0x26C5 | 0x26CE | 0x26D4 | 0x26EA | 0x26F2..=0x26F3 | 0x26F5 | 0x26FA | 0x26FD
                | 0x2705 | 0x270A..=0x270B | 0x2728 | 0x274C | 0x274E | 0x2753..=0x2755 | 0x2757
                | 0x2795..=0x2797 | 0x27B0 | 0x27BF | 0x2B1B..=0x2B1C | 0x2B50 | 0x2B55
        )
}

/// A font for c when the lettering's own lacks it: for an emoji an emoji font, otherwise a
/// plain one; then any that has it.
fn fallback(c: char, emoji: bool, bold: bool) -> Option<&'static Face> {
    static CACHE: Faces<(char, bool, bool)> = OnceLock::new();
    if let Some(f) = CACHE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&(c, emoji, bold))
    {
        return *f;
    }
    let db = system();
    let preferred: &[&str] = if emoji {
        &[
            "Noto Color Emoji",
            "Apple Color Emoji",
            "Segoe UI Emoji",
            "Noto Sans",
            "DejaVu Sans",
        ]
    } else {
        &[
            "Noto Sans",
            "DejaVu Sans",
            "Segoe UI Symbol",
            "Apple Symbols",
            "Noto Sans Symbols",
            "Noto Sans Symbols 2",
            "Noto Color Emoji",
            "Apple Color Emoji",
            "Segoe UI Emoji",
        ]
    };
    let f = preferred
        .iter()
        .filter_map(|fam| {
            let weight = if bold {
                fontdb::Weight::BOLD
            } else {
                fontdb::Weight::NORMAL
            };
            db.query(&fontdb::Query {
                families: &[fontdb::Family::Name(fam)],
                weight,
                ..Default::default()
            })
            .map(|id| (id, weight.0))
        })
        .chain(db.faces().map(|f| (f.id, f.weight.0)))
        .filter_map(|(id, w)| load_at(id, w))
        .find(|f| f.has(c));
    CACHE
        .get()
        .unwrap()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert((c, emoji, bold), f);
    f
}

/// Marks and joiners stay with the letter before them.
fn joins(c: char) -> bool {
    use unicode_general_category::{GeneralCategory as C, get_general_category};
    matches!(
        get_general_category(c),
        C::NonspacingMark | C::EnclosingMark | C::SpacingMark | C::Format
    ) || ('\u{fe00}'..='\u{fe0f}').contains(&c)
        || ('\u{1f3fb}'..='\u{1f3ff}').contains(&c)
}

/// The runs of text and the face each is lettered in.
pub fn runs(face: &'static Face, bold: bool, text: &str) -> Vec<(&'static Face, String)> {
    if text
        .chars()
        .all(|c| (face.has(c) || joins(c)) && !emoji_presentation(c))
        && !text.contains('\u{fe0f}')
    {
        return vec![(face, text.to_string())];
    }
    // (face, text, an emoji run): emoji and the rest are apart, as Pango's emoji iterator has them
    let mut out: Vec<(&'static Face, String, bool)> = Vec::new();
    let chars: Vec<char> = text.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        let emoji = emoji_presentation(c) || chars.get(i + 1) == Some(&'\u{fe0f}');
        let prev = out.last().map(|(f, _, e)| (*f, *e));
        let f = match prev {
            Some((cur, e)) if joins(c) => (cur, e),
            // a space after the lettering's own font stays in it; otherwise it goes with what
            // follows it (or, with nothing or an emoji after it, stays where it is): as Pango
            Some((cur, false)) if c == ' ' && std::ptr::eq(cur, face) => (face, false),
            _ if c == ' ' => {
                let next = chars.iter().skip(i).find(|c| **c != ' ').copied();
                let next_emoji = next.is_some_and(|n| {
                    emoji_presentation(n)
                        || chars.get(chars.iter().skip(i).position(|c| *c != ' ').unwrap() + i + 1)
                            == Some(&'\u{fe0f}')
                });
                match (next, prev) {
                    (Some(n), _) if !next_emoji => {
                        if face.has(n) {
                            (face, false)
                        } else {
                            (
                                fallback(n, false, bold)
                                    .filter(|f| f.has(' '))
                                    .unwrap_or(face),
                                false,
                            )
                        }
                    }
                    (_, Some((cur, false))) if cur.has(' ') => (cur, false),
                    _ => (face, false),
                }
            }
            _ if face.has(c) && !emoji => (face, false),
            _ => (fallback(c, emoji, bold).unwrap_or(face), emoji),
        };
        match out.last_mut() {
            Some((cur, run, e)) if std::ptr::eq(*cur, f.0) && *e == f.1 => run.push(c),
            _ => out.push((f.0, c.to_string(), f.1)),
        }
    }
    out.into_iter().map(|(f, t, _)| (f, t)).collect()
}

/// The faces of a family: (regular, bold, italic). Comic Relief is built in; another family
/// comes from the system's fonts, or is Comic Relief after all if there is none.
fn family(name: &str) -> (&'static Face, &'static Face, &'static Face) {
    static BUILT_IN: OnceLock<(&'static Face, &'static Face)> = OnceLock::new();
    let (r, b) = *BUILT_IN.get_or_init(|| {
        (
            leak(Face::new(REGULAR, 0).expect("the bundled font")),
            leak(Face::new(BOLD, 0).expect("the bundled font")),
        )
    });
    if name.is_empty() || name.eq_ignore_ascii_case("Comic Relief") {
        return (r, b, r);
    }
    static FAMILIES: Families = OnceLock::new();
    let key = name.to_lowercase();
    if let Some(f) = FAMILIES
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&key)
    {
        return *f;
    }
    let q = |weight, style| {
        let fam = [fontdb::Family::Name(name)];
        let id = system().query(&fontdb::Query {
            families: &fam,
            weight,
            style,
            ..Default::default()
        })?;
        // only this family will do, not the nearest one
        let ours = system()
            .face(id)?
            .families
            .iter()
            .any(|(f, _)| f.eq_ignore_ascii_case(name));
        if ours { load_at(id, weight.0) } else { None }
    };
    let set = match q(fontdb::Weight::NORMAL, fontdb::Style::Normal) {
        Some(reg) => (
            reg,
            q(fontdb::Weight::BOLD, fontdb::Style::Normal).unwrap_or(reg),
            q(fontdb::Weight::NORMAL, fontdb::Style::Italic).unwrap_or(reg),
        ),
        None => (r, b, r),
    };
    FAMILIES
        .get()
        .unwrap()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(key, set);
    set
}

/// A lettering style; sizes in panel units.
pub struct Style {
    face: &'static Face,
    pub bold: bool,
    pub italic: bool,
    pub size: f64,
    pub line_h: f64,
    cache: Mutex<HashMap<String, f64>>,
}

impl Style {
    pub fn new(size: f64, bold: bool, italic: bool, line: Option<f64>) -> Arc<Style> {
        Self::of("", size, bold, italic, line)
    }

    pub fn of(fam: &str, size: f64, bold: bool, italic: bool, line: Option<f64>) -> Arc<Style> {
        let (r, b, i) = family(fam);
        Arc::new(Style {
            face: if bold {
                b
            } else if italic {
                i
            } else {
                r
            },
            bold,
            italic,
            size,
            line_h: line.unwrap_or_else(|| round_half_even(size * 1.05)),
            cache: Mutex::new(HashMap::new()),
        })
    }

    pub fn face(&self) -> &'static Face {
        self.face
    }

    /// The glyphs of a line, placed as width() measures it.
    pub fn glyphs(&self, text: &str) -> Vec<Placed> {
        let mut out = Vec::new();
        let mut x0 = 0.0;
        for (face, t) in runs(self.face, self.bold, text) {
            let (gs, w) = face.place(&t, self.size);
            out.extend(gs.into_iter().map(|(glyph, x, dx, dy)| Placed {
                face,
                glyph,
                x: x0 + x,
                dx,
                dy,
            }));
            x0 += w;
        }
        out
    }

    pub fn width(&self, text: &str) -> f64 {
        let mut c = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(w) = c.get(text) {
            return *w;
        }
        let w = runs(self.face, self.bold, text)
            .iter()
            .map(|(f, t)| f.run(t, self.size))
            .sum();
        if c.len() > 5000 {
            c.clear();
        }
        c.insert(text.to_string(), w);
        w
    }
}

/// Python's round(): halves to even.
pub fn round_half_even(x: f64) -> f64 {
    let r = x.round();
    if (x - x.trunc()).abs() == 0.5 && r % 2.0 != 0.0 {
        r - x.signum()
    } else {
        r
    }
}

/// The comic's styles for a family and size.
pub struct Fonts {
    pub balloon: Arc<Style>,
    pub whisper: Arc<Style>,
    pub bold: Arc<Style>,
    pub title: Arc<Style>,
    pub star: Arc<Style>,
    pub small: Arc<Style>,
}

impl Fonts {
    pub fn new(size: f64) -> Fonts {
        Self::family("", size)
    }

    pub fn family(fam: &str, size: f64) -> Fonts {
        Fonts {
            balloon: Style::of(fam, size, false, false, None),
            whisper: Style::of(fam, size, false, true, None),
            bold: Style::of(fam, size, true, false, None),
            title: Style::of(
                fam,
                size * 1.6,
                true,
                false,
                Some(round_half_even(size * 1.75)),
            ),
            star: Style::of(fam, size, true, false, Some(round_half_even(size * 1.1))),
            small: Style::of(
                fam,
                size * 0.8,
                false,
                false,
                Some(round_half_even(size * 0.9)),
            ),
        }
    }

    pub fn for_kind(&self, kind: &str) -> &Arc<Style> {
        match kind {
            "whisper" => &self.whisper,
            "shout" => &self.bold,
            _ => &self.balloon,
        }
    }
}

/// A text's width, for comparing with other measurers (tests).
#[uniffi::export]
pub fn comic_text_width(family: String, text: String, size: f64, bold: bool, italic: bool) -> f64 {
    Style::of(&family, size, bold, italic, None).width(&text)
}
