//! Word wrap for balloons: at spaces, then at hyphens and hyphenation points, evened out
//! for a rounder balloon.

use std::collections::HashSet;

use super::hyph::{self, Lang};
use super::lettering::Style;
use super::text::{is_alnum, is_alpha, is_decimal};

pub struct Wrapper<'a> {
    style: &'a Style,
    /// words never to break (link labels)
    pub keep: HashSet<String>,
    h: &'static hyph::Hyphenator,
    pub hard_broke: bool,
    pub hyphens: usize,
    pub fill: bool,
}

fn sub(w: &[char], a: usize, b: usize) -> String {
    w[a..b].iter().collect()
}

impl<'a> Wrapper<'a> {
    pub fn new(style: &'a Style, lang: Lang) -> Wrapper<'a> {
        Wrapper {
            style,
            keep: HashSet::new(),
            h: hyph::get(lang),
            hard_broke: false,
            hyphens: 0,
            fill: false,
        }
    }

    fn width(&self, t: &str) -> f64 {
        self.style.width(t)
    }

    /// The longest head of w that fits in room, as (k, head): a break after a hyphen already
    /// in the word, or at a hyphenation point (adds "-").
    fn hyphen_fit(&self, w: &[char], room: f64) -> (usize, String) {
        let ws: String = w.iter().collect();
        if self.keep.iter().any(|k| ws.contains(k.as_str())) {
            return (0, String::new());
        }
        let n = w.len();
        let mut cands: Vec<(usize, String)> = (2..n.saturating_sub(1))
            .filter(|&k| w[k - 1] == '-' && is_alpha(w[k - 2]))
            .map(|k| (k, sub(w, 0, k)))
            .collect();
        // runs of letters ([^\W\d_]+)
        let letter = |c: char| is_alnum(c) && !is_decimal(c);
        let mut i = 0;
        while i < n {
            if !letter(w[i]) {
                i += 1;
                continue;
            }
            let a = i;
            while i < n && letter(w[i]) {
                i += 1;
            }
            let b = i;
            if b - a < 6 || b - a > 40 {
                continue;
            }
            let pts = self.h.points(&sub(w, a, b));
            for k in 3..(b - a).saturating_sub(2) {
                if pts.contains(&k) {
                    cands.push((a + k, sub(w, 0, a + k) + "-"));
                }
            }
        }
        cands.sort_by(|x, y| y.cmp(x));
        for (k, head) in cands {
            if self.width(&head) <= room {
                return (k, head);
            }
        }
        (0, String::new())
    }

    pub fn wrap_at(&mut self, s: &str, max_w: f64) -> Vec<String> {
        let mut lines: Vec<String> = Vec::new();
        let mut line = String::new();
        self.hard_broke = false;
        self.hyphens = 0;
        let space = self.width(" ");
        for word in s.split_whitespace() {
            let mut w: Vec<char> = word.chars().collect();
            loop {
                let ws: String = w.iter().collect();
                let line_w = if line.is_empty() {
                    0.0
                } else {
                    self.width(&line) + space
                };
                if line_w + self.width(&ws) <= max_w {
                    break;
                }
                let room = max_w - line_w;
                if self.width(&ws) > max_w || (self.fill && room >= max_w / 2.0) {
                    let (k, head) = self.hyphen_fit(&w, room);
                    if k > 0 {
                        self.hyphens += 1;
                        line = if line.is_empty() {
                            head
                        } else {
                            format!("{line} {head}")
                        };
                        w.drain(..k);
                        lines.push(std::mem::take(&mut line));
                        continue;
                    }
                }
                if !line.is_empty() {
                    lines.push(std::mem::take(&mut line));
                    continue;
                }
                if self.width(&ws) <= max_w {
                    break;
                }
                let mut k = (w.len() - 1).max(1); // (one letter wider than the balloon: as it is)
                while k > 1 && self.width(&sub(&w, 0, k)) > max_w {
                    k -= 1;
                }
                lines.push(sub(&w, 0, k));
                w.drain(..k);
                self.hard_broke = true;
            }
            if !w.is_empty() {
                let ws: String = w.iter().collect();
                line = if line.is_empty() {
                    ws
                } else {
                    format!("{line} {ws}")
                };
            }
        }
        if !line.is_empty() || lines.is_empty() {
            lines.push(line);
        }
        lines
    }

    pub fn widest(&self, lines: &[String]) -> f64 {
        lines.iter().map(|t| self.width(t)).fold(0.0, f64::max)
    }

    /// As many lines as needed at full width, evened out for a rounder balloon.
    pub fn wrap(&mut self, s: &str, max_w: f64) -> Vec<String> {
        let best = self.wrap_at(s, max_w);
        if best.len() < 2 {
            return best;
        }
        let (want, hy) = (best.len(), self.hyphens);
        let (mut lo, mut hi) = (20i64, max_w as i64);
        while lo < hi {
            let mid = (lo + hi).div_euclid(2);
            let n = self.wrap_at(s, mid as f64).len();
            if n <= want && self.hyphens <= hy && !self.hard_broke {
                hi = mid;
            } else {
                lo = mid + 1;
            }
        }
        self.wrap_at(s, lo as f64)
    }
}
