//! The characters and backgrounds: vector parts (SVG, made by tools/vectorize_art.py from the
//! Comic Chat .avb files), put together the way Comic Chat did: a face and a torso (or one
//! body) per pose. Here what the layout needs: which parts, where, how big.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const EMO_FALLBACK: &[(&str, &str)] = &[
    ("laugh", "happy"),
    ("wink", "happy"),
    ("bored", "sad"),
    ("angry", "surprised"),
];

fn fallbacks(emo: &str) -> Vec<&'static str> {
    EMO_FALLBACK
        .iter()
        .filter(|(e, _)| *e == emo)
        .map(|(_, f)| *f)
        .collect()
}

/// One SVG layer (face, torso or body) placed in the character's frame.
#[derive(Debug, Clone)]
pub struct Part {
    pub path: PathBuf,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// where the face is (the tail points there), and the top of the head
    pub fx: f64,
    pub hy: f64,
}

/// The size an SVG says it has (width="..." height="..." on its root).
fn svg_size(path: &Path) -> Option<(f64, f64)> {
    use std::io::Read;
    let mut head = [0u8; 400];
    let n = std::fs::File::open(path).ok()?.read(&mut head).ok()?;
    let s = String::from_utf8_lossy(&head[..n]);
    let root = &s[s.find("<svg")?..];
    let root = &root[..root.find('>')?];
    let attr = |name: &str| -> Option<f64> {
        let i = root.find(&format!(" {name}=\""))? + name.len() + 3;
        root[i..]
            .split('"')
            .next()?
            .trim_end_matches("px")
            .parse()
            .ok()
    };
    Some((attr("width")?, attr("height")?))
}

#[derive(Debug, Clone)]
pub struct Pose {
    pub parts: Vec<Arc<Part>>,
    pub face_x: f64,
    pub head_y: f64,
    /// the neutral pose's box (x, y, w, h): sets the scale
    pub bx: (f64, f64, f64, f64),
}

/// Parts by name, in the order of parts.txt.
#[derive(Debug, Default, Clone)]
struct Table(Vec<(String, Arc<Part>)>);

impl Table {
    fn get(&self, k: &str) -> Option<&Arc<Part>> {
        self.0.iter().find(|(n, _)| n == k).map(|(_, p)| p)
    }
    fn set(&mut self, k: String, p: Arc<Part>) {
        match self.0.iter_mut().find(|(n, _)| *n == k) {
            Some(e) => e.1 = p,
            None => self.0.push((k, p)),
        }
    }
    fn first(&self) -> Option<&Arc<Part>> {
        self.0.first().map(|(_, p)| p)
    }
}

#[derive(Debug)]
pub struct Character {
    pub name: String,
    pub simple: bool,
    pub torsofirst: bool,
    faces: Table,
    torsos: Table,
    bodies: Table,
    pub bx: (f64, f64, f64, f64),
    pub icon: Option<PathBuf>,
}

impl Character {
    fn load(name: &str, folder: &Path) -> Option<Character> {
        let text = std::fs::read_to_string(folder.join("parts.txt")).ok()?;
        let (mut simple, mut torsofirst) = (true, true);
        let (mut faces, mut torsos, mut bodies) =
            (Table::default(), Table::default(), Table::default());
        for line in text.lines() {
            let f: Vec<&str> = line.split_whitespace().collect();
            match f.first().copied() {
                Some("simple") => simple = f.get(1) == Some(&"1"),
                Some("torsofirst") => torsofirst = f.get(1) == Some(&"1"),
                Some(k @ ("face" | "torso" | "body")) if f.len() >= 5 => {
                    let svg = folder.join(format!("{}.svg", f[2]));
                    let Some((w, h)) = svg_size(&svg) else {
                        continue;
                    };
                    let num = |i: usize| {
                        f.get(i)
                            .and_then(|v| v.parse::<i64>().ok())
                            .map(|v| v as f64)
                    };
                    let (Some(x), Some(y)) = (num(3), num(4)) else {
                        continue;
                    };
                    let (fx, hy) = if f.len() >= 7 {
                        (num(5).unwrap_or(x + w / 2.0), num(6).unwrap_or(y + h / 2.0))
                    } else {
                        (x + w / 2.0, y + h / 2.0)
                    };
                    let part = Arc::new(Part {
                        path: svg,
                        x,
                        y,
                        w,
                        h,
                        fx,
                        hy,
                    });
                    let t = match k {
                        "face" => &mut faces,
                        "torso" => &mut torsos,
                        _ => &mut bodies,
                    };
                    t.set(f[1].to_lowercase(), part);
                }
                _ => {}
            }
        }
        let n: Vec<Arc<Part>> = if simple {
            vec![bodies.get("neutral").or(bodies.first())?.clone()]
        } else {
            vec![
                faces.get("neutral")?.clone(),
                torsos.get("neutral")?.clone(),
            ]
        };
        let x0 = n.iter().map(|p| p.x).fold(f64::INFINITY, f64::min);
        let y0 = n.iter().map(|p| p.y).fold(f64::INFINITY, f64::min);
        let x1 = n
            .iter()
            .map(|p| p.x + p.w)
            .fold(f64::NEG_INFINITY, f64::max);
        let y1 = n
            .iter()
            .map(|p| p.y + p.h)
            .fold(f64::NEG_INFINITY, f64::max);
        let icon = folder.join("_icon.svg");
        Some(Character {
            name: name.to_string(),
            simple,
            torsofirst,
            faces,
            torsos,
            bodies,
            bx: (x0, y0, x1 - x0, y1 - y0),
            icon: icon.exists().then_some(icon),
        })
    }

    fn face(&self, emo: &str) -> Arc<Part> {
        std::iter::once(emo)
            .chain(fallbacks(emo))
            .chain(std::iter::once("neutral"))
            .find_map(|n| self.faces.get(n))
            .or(self.faces.first())
            .expect("a face")
            .clone()
    }

    /// Comic Chat's GetBodyFromEmotion: the stronger rule that has a picture wins.
    pub fn resolve(&self, emo: &str, gest: &str, gest_first: bool) -> Pose {
        if self.simple {
            let a = if gest != "none" {
                self.bodies.get(gest)
            } else {
                None
            };
            let mut b = if emo != "neutral" {
                self.bodies.get(emo)
            } else {
                None
            };
            if b.is_none() && emo != "neutral" {
                b = fallbacks(emo)
                    .into_iter()
                    .find_map(|alt| self.bodies.get(alt));
            }
            let body = if gest_first { a.or(b) } else { b.or(a) };
            let body = body
                .or(self.bodies.get("neutral"))
                .or(self.bodies.first())
                .expect("a body")
                .clone();
            let (fx, hy) = (body.fx, body.hy);
            return Pose {
                parts: vec![body],
                face_x: fx,
                head_y: hy,
                bx: self.bx,
            };
        }
        let face = self.face(emo);
        let tg = if gest != "none" {
            self.torsos.get(gest)
        } else {
            None
        };
        let te = if emo != "neutral" {
            self.torsos.get(emo)
        } else {
            None
        };
        let torso = if gest_first { tg.or(te) } else { te.or(tg) };
        let torso = torso
            .or(self.torsos.get("neutral"))
            .expect("a torso")
            .clone();
        let (fx, hy) = (face.fx, face.hy);
        let parts = if self.torsofirst {
            vec![torso, face]
        } else {
            vec![face, torso]
        };
        Pose {
            parts,
            face_x: fx,
            head_y: hy,
            bx: self.bx,
        }
    }

    pub fn neutral_face(&self) -> Option<Arc<Part>> {
        self.faces.get("neutral").cloned()
    }
}

/// All characters (loaded on first use) and backgrounds.
pub struct Library {
    pub root: PathBuf,
    pub names: Vec<String>,
    chars: Mutex<HashMap<String, Arc<Character>>>,
    pub backgrounds: Vec<(String, PathBuf)>,
    pub default_background: String,
}

impl Library {
    pub fn new(root: &Path) -> Library {
        let cdir = root.join("characters");
        let mut names: Vec<String> = std::fs::read_dir(&cdir)
            .map(|d| {
                d.filter_map(|e| e.ok())
                    .filter(|e| e.path().join("parts.txt").exists())
                    .filter_map(|e| e.file_name().into_string().ok())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        let mut backgrounds: Vec<(String, PathBuf)> = std::fs::read_dir(root.join("backgrounds"))
            .map(|d| {
                d.filter_map(|e| e.ok())
                    .filter_map(|e| {
                        let n = e.file_name().into_string().ok()?;
                        Some((n.strip_suffix(".png")?.to_string(), e.path()))
                    })
                    .collect()
            })
            .unwrap_or_default();
        backgrounds.sort();
        let default_background = std::fs::read_to_string(root.join("background.txt"))
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|_| backgrounds.first().map(|b| b.0.clone()).unwrap_or_default());
        Library {
            root: root.to_path_buf(),
            names,
            chars: Mutex::new(HashMap::new()),
            backgrounds,
            default_background,
        }
    }

    /// The character (the first one for a name there is none of).
    pub fn char(&self, name: &str) -> Option<Arc<Character>> {
        let name = if self.names.iter().any(|n| n == name) {
            name
        } else {
            self.names.first()?
        };
        let mut c = self.chars.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(ch) = c.get(name) {
            return Some(ch.clone());
        }
        let ch = Arc::new(Character::load(
            name,
            &self.root.join("characters").join(name),
        )?);
        c.insert(name.to_string(), ch.clone());
        Some(ch)
    }
}
