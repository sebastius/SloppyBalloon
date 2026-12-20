//! A panel's layout, after Comic Chat's CUnitPanel::LayoutAvatars and LayoutBalloons
//! (panel.cpp, balloon.cpp): bodies are scaled to panel height / 1.9, the camera zooms in
//! until they fill the width (not further than keeping the heads in view), balloons go in
//! reading order, each as high as it can, without crossing the tails of earlier balloons.
//! In panel units (PW x PH).

use super::art::{Library, Pose};
use super::engine::{Actor, Balloon, Panel};
use super::lettering::Fonts;

pub const PW: f64 = 252.0;
pub const PH: f64 = 252.0;
pub const BORDER: f64 = 2.0;
pub const BAL_TOP: f64 = 6.0;
pub const BAL_PAD_X: f64 = 10.0;
pub const BAL_PAD_Y: f64 = 6.0;
pub const BAL_GAP: f64 = 4.0;
pub const MAX_LINES: usize = 7;
pub const MAX_STARS: usize = 9;
pub const MAX_ACTORS: usize = 4;
pub const MAX_BALLOONS: usize = 8;
pub const BAL_BOTTOM: f64 = 122.0; // PH // 2 - 4
pub const TEXT_MAX_W: f64 = PW - 2.0 * BORDER - 2.0 * BAL_PAD_X - 8.0;
pub const MAX_BODY_H: f64 = PH / 1.9;

/// A character in the panel.
#[derive(Debug, Clone)]
pub struct Placed {
    pub pose: Pose,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// +1: faces right
    pub f: i32,
    pub tip_x: f64,
    pub tip_y: f64,
}

/// A balloon in the panel; its tail goes from (xb, bottom) to (tx, ty).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BPos {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// a balloon joined to the next one of the same speaker: its tail goes to that one
    pub connector: bool,
    pub tx: f64,
    pub ty: f64,
    pub xb: f64,
}

/// Comic Chat's little random numbers, the same in every run.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed & 0xFFFF_FFFF)
    }
    pub fn draw(&mut self) -> f64 {
        self.0 = (self.0.wrapping_mul(1664525).wrapping_add(1013904223)) & 0xFFFF_FFFF;
        (self.0 >> 8) as f64 / 16777216.0
    }
    /// The seed of a panel's balloon (salt: 1 for placing, 7 for drawing).
    pub fn of(seq: u64, j: usize, salt: u64) -> Rng {
        Rng::new(
            seq.wrapping_mul(2654435761)
                .wrapping_add(j as u64 * 40503)
                .wrapping_add(salt),
        )
    }
}

pub fn clamp(v: f64, lo: f64, hi: f64) -> f64 {
    if v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    }
}

pub struct Layout<'a> {
    pub fonts: &'a Fonts,
    pub lib: &'a Library,
}

impl Layout<'_> {
    pub fn pose_of(&self, a: &Actor) -> Option<Pose> {
        self.lib
            .char(&a.look)
            .map(|c| c.resolve(&a.emo, &a.gest, a.gest_first))
    }

    pub fn layout(&self, p: &Panel) -> (Vec<Placed>, f64) {
        let poses: Vec<Pose> = p.actors.iter().filter_map(|a| self.pose_of(a)).collect();
        let n = poses.len();
        if n == 0 || n != p.actors.len() {
            return (Vec::new(), 1.0);
        }
        let (mut w, mut h) = (Vec::new(), Vec::new());
        let mut max_head: f64 = 0.0;
        for ps in &poses {
            let bx = ps.bx;
            let sc = MAX_BODY_H / bx.3;
            h.push(MAX_BODY_H);
            w.push(bx.2 * sc);
            max_head = max_head.max((ps.head_y - bx.1) * sc);
        }
        let total: f64 = w.iter().sum();
        let avail = PW - 2.0 * BORDER;
        let mut zoom = 1.0;
        if total > avail {
            let r = avail / total;
            w.iter_mut().for_each(|x| *x *= r);
            h.iter_mut().for_each(|x| *x *= r);
        } else if !p.establishing {
            zoom = avail / total;
            if max_head > 0.0 {
                zoom = zoom.min(MAX_BODY_H / (max_head * 1.2));
            }
            if zoom < 1.1 {
                zoom = 1.0;
            }
        }
        let top: Vec<f64> = h.iter().map(|x| PH - x).collect();
        w.iter_mut().for_each(|x| *x *= zoom);
        h.iter_mut().for_each(|x| *x *= zoom);
        let margin = (avail - w.iter().sum::<f64>()) / (n as f64 + 1.0);
        let mut x = BORDER + margin;
        let mut out = Vec::new();
        for (i, ps) in poses.into_iter().enumerate() {
            let mut f = if n == 1 || i == 0 {
                1
            } else if i == n - 1 {
                -1
            } else {
                1
            };
            if n >= 3 && 0 < i && i < n - 1 {
                // a middle one turns to whoever spoke before it
                for k in 1..p.balloons.len() {
                    if p.balloons[k].actor == i as i32 {
                        let prev = p.balloons[k - 1].actor;
                        f = if 0 <= prev && (prev as usize) < i {
                            -1
                        } else {
                            1
                        };
                        break;
                    }
                }
            }
            let bx = ps.bx;
            let fx = (ps.face_x - bx.0) * w[i] / bx.2;
            let tip_x = if f > 0 { x + fx } else { x + w[i] - fx };
            out.push(Placed {
                pose: ps,
                x,
                y: top[i],
                w: w[i],
                h: h[i],
                f,
                tip_x,
                tip_y: top[i] - 4.0,
            });
            x += w[i] + margin;
        }
        (out, zoom)
    }

    pub fn stack_h(&self, b: &Balloon) -> f64 {
        let lh = self.fonts.for_kind(&b.kind).line_h;
        // an answer's quote: a small line above its text
        let quote = if b.quote.is_empty() {
            0.0
        } else {
            self.fonts.small.line_h
        };
        if b.kind == "caption" || b.kind == "action" {
            b.lines.len() as f64 * lh + 6.0 + quote
        } else {
            b.lines.len() as f64 * lh + 2.0 * BAL_PAD_Y + quote
        }
    }

    pub fn balloon_w(b: &Balloon) -> f64 {
        if b.kind == "caption" || b.kind == "action" {
            b.w + 12.0
        } else {
            b.w + 2.0 * BAL_PAD_X
        }
    }

    pub fn has_tail(p: &Panel, b: &Balloon) -> bool {
        b.kind != "caption"
            && b.kind != "action"
            && 0 <= b.actor
            && (b.actor as usize) < p.actors.len()
    }

    pub fn tail_start(x: f64, w: f64, bottom: f64, tx: f64, ty: f64) -> f64 {
        let mut xb = clamp(tx, x + 10.0, x + w - 10.0);
        let height = (ty - bottom).max(3.0);
        if (tx - xb).abs() > height {
            xb = tx - height.copysign(tx - xb);
        }
        clamp(xb, x + 8.0, x + w - 8.0)
    }

    #[allow(clippy::too_many_arguments)]
    fn seg_hits(
        x0: f64,
        y0: f64,
        x1: f64,
        y1: f64,
        r: f64,
        rx: f64,
        ry: f64,
        rw: f64,
        rh: f64,
    ) -> bool {
        (0..17).any(|k| {
            let t = k as f64 / 16.0;
            let (x, y) = (x0 + (x1 - x0) * t, y0 + (y1 - y0) * t);
            x + r > rx && x - r < rx + rw && y + r > ry && y - r < ry + rh
        })
    }

    /// Where the balloons go; false if they do not all fit.
    pub fn place_balloons(&self, p: &Panel, l: &[Placed]) -> (bool, Vec<BPos>) {
        let mut out: Vec<BPos> = Vec::new();
        let mut ok_all = true;
        for (j, b) in p.balloons.iter().enumerate() {
            let mut o = BPos {
                w: Self::balloon_w(b),
                h: self.stack_h(b),
                ..BPos::default()
            };
            let tail = Self::has_tail(p, b) && (b.actor as usize) < l.len();
            let (tx, ty) = if tail {
                (l[b.actor as usize].tip_x, l[b.actor as usize].tip_y)
            } else {
                (PW / 2.0, PH)
            };
            let pb = if j > 0 {
                Some(&p.balloons[j - 1])
            } else {
                None
            };
            let join_prev = tail
                && pb.is_some_and(|q| {
                    Self::has_tail(p, q)
                        && q.actor == b.actor
                        && q.kind != "think"
                        && b.kind != "think"
                });
            let lo = BORDER + 3.0;
            let mut hi = PW - BORDER - 3.0 - o.w;
            if hi < lo {
                hi = lo;
            }
            let mut rnd = Rng::of(p.seq, j, 1);
            let pref = if b.kind == "caption" || b.kind == "action" {
                lo
            } else {
                tx - o.w * (0.2 + 0.6 * rnd.draw())
            };
            let pref = clamp(pref, lo, hi);
            let prev = out.last().cloned();
            let prev_top = prev.as_ref().map(|q| q.y).unwrap_or(BAL_TOP);
            let prev_bottom = prev.as_ref().map(|q| q.y + q.h).unwrap_or(BAL_TOP);
            let prev_right = prev.as_ref().map(|q| q.x + q.w).unwrap_or(0.0);
            let (mut best_y, mut best_x) = (1e9, None);
            let steps = ((hi - lo) / 2.0) as i64 + 2;
            for k in 0..steps {
                let x = pref + if k & 1 == 1 { 1.0 } else { -1.0 } * ((k + 1) / 2) as f64 * 2.0;
                if x < lo || x > hi {
                    continue;
                }
                if join_prev {
                    let q = &out[j - 1];
                    if (x + o.w).min(q.x + q.w) - x.max(q.x) < 16.0 {
                        continue;
                    }
                }
                let mut y = BAL_TOP.max(prev_top);
                let mut ok = true;
                for _ in 0..12 {
                    let mut moved = false;
                    if j > 0 && y < prev_bottom + BAL_GAP && x < prev_right + 2.0 {
                        y = prev_bottom + BAL_GAP;
                        moved = true;
                    }
                    for (i, q) in out.iter().enumerate().take(j) {
                        if x < q.x + q.w + 2.0
                            && x + o.w + 2.0 > q.x
                            && y < q.y + q.h + BAL_GAP
                            && y + o.h + BAL_GAP > q.y
                        {
                            y = q.y + q.h + BAL_GAP;
                            moved = true;
                        }
                        if Self::has_tail(p, &p.balloons[i])
                            && !q.connector
                            && Self::seg_hits(q.xb, q.y + q.h, q.tx, q.ty, 4.0, x, y, o.w, o.h)
                        {
                            ok = false;
                            break;
                        }
                    }
                    if !moved || !ok {
                        break;
                    }
                }
                if !ok || y + o.h > BAL_BOTTOM {
                    continue;
                }
                if tail {
                    let xb = if b.kind == "think" {
                        x + o.w / 2.0
                    } else {
                        Self::tail_start(x, o.w, y + o.h, tx, ty)
                    };
                    let upto = j - usize::from(join_prev);
                    if out
                        .iter()
                        .take(upto)
                        .any(|q| Self::seg_hits(xb, y + o.h, tx, ty, 3.0, q.x, q.y, q.w, q.h))
                    {
                        continue;
                    }
                }
                if y < best_y {
                    best_y = y;
                    best_x = Some(x);
                }
            }
            let Some(bx) = best_x else {
                o.x = pref;
                o.y = prev_bottom + BAL_GAP;
                o.tx = tx;
                o.ty = ty;
                o.xb = Self::tail_start(o.x, o.w, o.y + o.h, tx, ty);
                out.push(o);
                ok_all = false;
                continue;
            };
            o.x = bx;
            o.y = best_y;
            o.tx = tx;
            o.ty = ty;
            o.xb = if b.kind == "think" {
                o.x + o.w / 2.0
            } else {
                Self::tail_start(o.x, o.w, o.y + o.h, tx, ty)
            };
            if join_prev {
                let q = &mut out[j - 1];
                q.connector = true;
                q.tx = clamp(q.xb, o.x + 10.0, o.x + o.w - 10.0);
                q.ty = o.y + 4.0;
                q.xb = clamp(q.tx, q.x + 8.0, q.x + q.w - 8.0);
            }
            out.push(o);
        }
        (ok_all, out)
    }

    pub fn fits(&self, p: &Panel) -> bool {
        if p.kind == "title" || p.kind == "image" {
            return false;
        }
        let (l, _) = self.layout(p);
        self.place_balloons(p, &l).0
    }
}
