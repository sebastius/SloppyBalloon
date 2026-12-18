"""Draws comic panels with Cairo, in panel units (Geom.PW x Geom.PH).

The layout follows Comic Chat's CUnitPanel::LayoutAvatars and LayoutBalloons
(panel.cpp, balloon.cpp), ported from the WHY2025 badge app: bodies are scaled
to panel height / 1.9, the camera zooms in until they fill the width (not
further than keeping the heads in view), balloons go in reading order, each as
high as it can, without crossing the tails of earlier balloons."""
import math
from dataclasses import dataclass

import cairo

from . import art
from .engine import G
from .lettering import Fonts
from ..i18n import _ as tr

MAX_BODY_H = G.PH / 1.9


@dataclass
class Placed:
    pose: object
    x: float
    y: float
    w: float
    h: float
    f: int          # +1 faces right
    tip_x: float
    tip_y: float


@dataclass
class BPos:
    x: float
    y: float
    w: float
    h: float
    connector: bool = False
    tx: float = 0
    ty: float = 0
    xb: float = 0


class Rng:
    def __init__(self, seed):
        self.s = seed & 0xFFFFFFFF

    def __call__(self):
        self.s = (self.s * 1664525 + 1013904223) & 0xFFFFFFFF
        return (self.s >> 8) / 16777216.0


def clamp(v, lo, hi):
    return lo if v < lo else hi if v > hi else v


class Theme:
    def __init__(self, ink=(0, 0, 0), paper=(1, 1, 1), page=(0.93, 0.93, 0.93), tag=(0.35, 0.35, 0.35),
                 invert=False):
        """invert: a dark strip (light ink on dark paper); the art's lightness is turned
        around, its hues are kept."""
        self.ink, self.paper, self.page, self.tag, self.invert = ink, paper, page, tag, invert
        # balloons that mention you: the paper tinted yellow, like a highlighter
        k = 0.28 if invert else 0.45
        self.hl = tuple(p + (y - p) * k for p, y in zip(paper, (1.0, 0.86, 0.25)))


class Renderer:
    def __init__(self, fonts=None, library=None, background=None, theme=None, name_tags=True):
        self.fonts = fonts or Fonts()
        self.lib = library or art.library()
        self.background = background or self.lib.default_background
        self.theme = theme or Theme()
        self.name_tags = name_tags
        # picture(url, panel) -> GdkPixbuf or None; set by the app, loads in the background
        self.picture = None
        self._base = None          # the panel's own coordinates while drawing (for links)

    # ------------------------------------------------------------ layout
    def pose_of(self, a):
        return self.lib.char(a.look).resolve(a.emo, a.gest, a.gest_first)

    def layout(self, p):
        n = len(p.actors)
        if not n:
            return [], 1.0
        poses = [self.pose_of(a) for a in p.actors]
        w, h = [], []
        max_head = 0
        for ps in poses:
            box = ps.ch.box
            sc = MAX_BODY_H / box[3]
            h.append(MAX_BODY_H)
            w.append(box[2] * sc)
            max_head = max(max_head, (ps.head_y - box[1]) * sc)
        total = sum(w)
        avail = G.PW - 2 * G.BORDER
        zoom = 1.0
        if total > avail:
            r = avail / total
            w = [x * r for x in w]
            h = [x * r for x in h]
            total = avail
        elif not p.establishing:
            zoom = avail / total
            if max_head > 0:
                zoom = min(zoom, MAX_BODY_H / (max_head * 1.2))
            if zoom < 1.1:
                zoom = 1.0
        top = [G.PH - x for x in h]
        w = [x * zoom for x in w]
        h = [x * zoom for x in h]
        margin = (avail - sum(w)) / (n + 1)
        x = G.BORDER + margin
        out = []
        for i in range(n):
            f = 1 if (n == 1 or i == 0) else (-1 if i == n - 1 else 1)
            if n >= 3 and 0 < i < n - 1:
                # a middle one turns to whoever spoke before it
                for k in range(1, len(p.balloons)):
                    if p.balloons[k].actor == i:
                        prev = p.balloons[k - 1].actor
                        f = -1 if 0 <= prev < i else 1
                        break
            ps = poses[i]
            box = ps.ch.box
            fx = (ps.face_x - box[0]) * w[i] / box[2]
            tip_x = x + fx if f > 0 else x + w[i] - fx
            out.append(Placed(ps, x, top[i], w[i], h[i], f, tip_x, top[i] - 4))
            x += w[i] + margin
        return out, zoom

    # ------------------------------------------------------------ balloon placement
    def stack_h(self, b):
        lh = self.fonts.for_kind(b.kind).line_h
        if b.kind in ("caption", "action"):
            return len(b.lines) * lh + 6
        return len(b.lines) * lh + 2 * G.BAL_PAD_Y

    def balloon_w(self, b):
        return b.w + 12 if b.kind in ("caption", "action") else b.w + 2 * G.BAL_PAD_X

    @staticmethod
    def has_tail(p, b):
        return b.kind not in ("caption", "action") and 0 <= b.actor < len(p.actors)

    @staticmethod
    def tail_start(x, w, bottom, tx, ty):
        xb = clamp(tx, x + 10, x + w - 10)
        height = max(3, ty - bottom)
        if abs(tx - xb) > height:
            xb = tx - math.copysign(height, tx - xb)
        return clamp(xb, x + 8, x + w - 8)

    @staticmethod
    def seg_hits(x0, y0, x1, y1, r, rx, ry, rw, rh):
        for k in range(17):
            t = k / 16
            x, y = x0 + (x1 - x0) * t, y0 + (y1 - y0) * t
            if x + r > rx and x - r < rx + rw and y + r > ry and y - r < ry + rh:
                return True
        return False

    def place_balloons(self, p, L):
        out = []
        ok_all = True
        for j, b in enumerate(p.balloons):
            o = BPos(0, 0, self.balloon_w(b), self.stack_h(b))
            tail = self.has_tail(p, b)
            tx = L[b.actor].tip_x if tail else G.PW / 2
            ty = L[b.actor].tip_y if tail else G.PH
            join_prev = (j > 0 and tail and self.has_tail(p, p.balloons[j - 1]) and
                         p.balloons[j - 1].actor == b.actor and "think" not in (p.balloons[j - 1].kind, b.kind))
            lo, hi = G.BORDER + 3, G.PW - G.BORDER - 3 - o.w
            if hi < lo:
                hi = lo
            rnd = Rng(p.seq * 2654435761 + j * 40503 + 1)
            if b.kind in ("caption", "action"):
                pref = lo
            else:
                pref = tx - o.w * (0.2 + 0.6 * rnd())
            pref = clamp(pref, lo, hi)
            prev = out[j - 1] if j else None
            prev_top = prev.y if prev else G.BAL_TOP
            prev_bottom = prev.y + prev.h if prev else G.BAL_TOP
            prev_right = prev.x + prev.w if prev else 0
            best_y, best_x = 1e9, None
            for k in range(int((hi - lo) / 2) + 2):
                x = pref + (1 if k & 1 else -1) * ((k + 1) // 2) * 2
                if x < lo or x > hi:
                    continue
                if join_prev:
                    q = out[j - 1]
                    if min(x + o.w, q.x + q.w) - max(x, q.x) < 16:
                        continue
                y = max(G.BAL_TOP, prev_top)
                ok = True
                for _ in range(12):
                    moved = False
                    if j and y < prev_bottom + G.BAL_GAP and x < prev_right + 2:
                        y = prev_bottom + G.BAL_GAP
                        moved = True
                    for i in range(j):
                        q = out[i]
                        if x < q.x + q.w + 2 and x + o.w + 2 > q.x and y < q.y + q.h + G.BAL_GAP and \
                                y + o.h + G.BAL_GAP > q.y:
                            y = q.y + q.h + G.BAL_GAP
                            moved = True
                        if self.has_tail(p, p.balloons[i]) and not q.connector and \
                                self.seg_hits(q.xb, q.y + q.h, q.tx, q.ty, 4, x, y, o.w, o.h):
                            ok = False
                            break
                    if not moved or not ok:
                        break
                if not ok or y + o.h > G.BAL_BOTTOM:
                    continue
                if tail:
                    xb = x + o.w / 2 if b.kind == "think" else self.tail_start(x, o.w, y + o.h, tx, ty)
                    for i in range(j - (1 if join_prev else 0)):
                        q = out[i]
                        if self.seg_hits(xb, y + o.h, tx, ty, 3, q.x, q.y, q.w, q.h):
                            ok = False
                            break
                    if not ok:
                        continue
                if y < best_y:
                    best_y, best_x = y, x
            if best_x is None:
                o.x, o.y, o.tx, o.ty = pref, prev_bottom + G.BAL_GAP, tx, ty
                o.xb = self.tail_start(o.x, o.w, o.y + o.h, tx, ty)
                out.append(o)
                ok_all = False
                continue
            o.x, o.y, o.tx, o.ty = best_x, best_y, tx, ty
            o.xb = o.x + o.w / 2 if b.kind == "think" else self.tail_start(o.x, o.w, o.y + o.h, tx, ty)
            if join_prev:
                q = out[j - 1]
                q.connector = True
                q.tx = clamp(q.xb, o.x + 10, o.x + o.w - 10)
                q.ty = o.y + 4
                q.xb = clamp(q.tx, q.x + 8, q.x + q.w - 8)
            out.append(o)
        return ok_all, out

    def fits(self, p):
        if p.kind in ("title", "image"):
            return False
        L, _ = self.layout(p)
        return self.place_balloons(p, L)[0]

    # ------------------------------------------------------------ drawing helpers
    def _balloon_outline(self, b, o, rnd):
        """CBWoodringNormal::CreateBalloonSpline: corners of the text lines pushed
        out by a random border, small waves between, smoothed by a B-spline."""
        st = self.fonts.for_kind(b.kind)
        lh = st.line_h
        n = len(b.lines)
        cx = o.x + o.w / 2
        L, R = [], []
        for t in b.lines:
            w = st.width(t)
            L.append(cx - w / 2 - 7 - rnd() * 1.5)
            R.append(cx + w / 2 + 7 + rnd() * 1.5)
        L2, R2 = L[:], R[:]
        for i in range(n):
            if i > 0:
                L2[i] = min(L2[i], L[i - 1])
                R2[i] = max(R2[i], R[i - 1])
            if i + 1 < n:
                L2[i] = min(L2[i], L[i + 1])
                R2[i] = max(R2[i], R[i + 1])
        ty = o.y + G.BAL_PAD_Y
        top, bot = ty - 4.5, ty + n * lh + 3.5
        ctrl = []
        for i in range(n):
            ctrl.append((L2[i], top if i == 0 else ty + i * lh))
            ctrl.append((L2[i], bot if i == n - 1 else ty + (i + 1) * lh))
        for i in range(n - 1, -1, -1):
            ctrl.append((R2[i], bot if i == n - 1 else ty + (i + 1) * lh))
            ctrl.append((R2[i], top if i == 0 else ty + i * lh))
        full = []
        k = len(ctrl)
        for i in range(k):
            a, c = ctrl[i], ctrl[(i + 1) % k]
            full.append(a)
            d = math.hypot(c[0] - a[0], c[1] - a[1])
            waves = int(d / 10)
            for j in range(1, waves + 1):
                t = j / (waves + 1)
                sgn = 1.2 if j & 1 else 0.0
                nx, ny = (c[1] - a[1]) / d, -(c[0] - a[0]) / d
                full.append((a[0] + (c[0] - a[0]) * t - nx * sgn, a[1] + (c[1] - a[1]) * t - ny * sgn))
        return bspline(full, 6)

    def _lines(self, cr, b, x, y, w, centred, p=None):
        st = self.fonts.for_kind(b.kind)
        for t in b.lines:
            tw = st.width(t)
            lx = x + (w - tw) / 2 if centred else x + 6
            st.draw(cr, t, lx, y, self.theme.ink)
            for label, url in b.links:
                i = t.find(label)
                if i < 0:
                    continue
                x0, lw = lx + st.width(t[:i]), st.width(label)
                uy = y + st.line_h - 1.5
                cr.save()
                cr.set_source_rgb(*self.theme.ink)
                cr.set_line_width(0.8)
                cr.move_to(x0, uy)
                cr.line_to(x0 + lw, uy)
                cr.stroke()
                cr.restore()
                if p is not None and self._base is not None:
                    self._record_link(cr, p, x0, y, lw, st.line_h, url)
            y += st.line_h

    def _record_link(self, cr, p, x, y, w, h, url):
        """Where a link is, in panel units, for clicks."""
        inv = cairo.Matrix(*self._base)
        inv.invert()
        pts = [inv.transform_point(*cr.user_to_device(px, py)) for px, py in ((x, y), (x + w, y + h))]
        (x0, y0), (x1, y1) = pts
        p.links.append((min(x0, x1), min(y0, y1), abs(x1 - x0), abs(y1 - y0), url))

    def draw_balloon(self, cr, p, b, idx, o):
        th = self.theme
        rnd = Rng(p.seq * 2654435761 + idx * 40503 + 7)
        fill = th.hl if b.hl else th.paper
        cr.set_line_join(cairo.LINE_JOIN_ROUND)
        cr.set_line_cap(cairo.LINE_CAP_ROUND)
        if b.kind in ("caption", "action"):
            # CBWoodringBox: a plain box, text left-aligned
            cr.rectangle(o.x, o.y, o.w, o.h)
            cr.set_source_rgb(*fill)
            cr.fill_preserve()
            cr.set_source_rgb(*th.ink)
            cr.set_line_width(0.9)
            cr.stroke()
            self._lines(cr, b, o.x, o.y + 3, o.w, False, p)
            return
        curve = self._balloon_outline(b, o, rnd)
        speaker = self.has_tail(p, b)
        whisper = b.kind == "whisper"
        lw = 0.9

        def path(pts, close=True):
            cr.move_to(*pts[0])
            for q in pts[1:]:
                cr.line_to(*q)
            if close:
                cr.close_path()

        if b.kind == "think" or not speaker:
            path(curve)
            cr.set_source_rgb(*fill)
            cr.fill_preserve()
            cr.set_source_rgb(*th.ink)
            cr.set_line_width(lw)
            cr.stroke()
            self._lines(cr, b, o.x, o.y + G.BAL_PAD_Y, o.w, True, p)
            if not speaker:
                return
            # CBWoodringThink::Draw: bubbles from the head up to the balloon, widening
            ex, ey = o.x + o.w / 2, o.y + o.h - 1
            dy = o.ty - ey
            BH, GAP, END_W = 4.8, 3.2, 12.8
            nb = int((dy + GAP) / (BH + GAP))
            if nb <= 0:
                return
            vx, vy = ex - o.tx, ey - o.ty
            d = math.hypot(vx, vy)
            vx, vy = vx / d, vy / d
            spacing = (d - BH * nb) / (nb - 1) if nb > 1 else 0
            wd = (END_W - BH) / (2 * (nb - 1)) if nb > 1 else 0
            wa = 0
            cx, cy = o.tx + vx * BH / 2, o.ty + vy * BH / 2
            for _ in range(nb):
                cr.new_path()
                cr.save()
                cr.translate(cx, cy)
                cr.scale(BH / 2 + wa, BH / 2)
                cr.arc(0, 0, 1, 0, 2 * math.pi)
                cr.restore()
                cr.set_source_rgb(*fill)
                cr.fill_preserve()
                cr.set_source_rgb(*th.ink)
                cr.set_line_width(lw * 0.9)
                cr.stroke()
                cx += vx * (BH + spacing)
                cy += vy * (BH + spacing)
                wa += wd
            return
        # tail: leaves the balloon bottom near the speaker (AddArrow)
        xb = o.xb
        yb = max((q[1] for q in curve if abs(q[0] - xb) < 1.5), default=o.y + o.h)
        tip_y = max(o.ty, yb + 3)
        hw = 3.5 if o.connector else 4.5
        length = math.hypot(o.tx - xb, tip_y - yb)
        bend = 0.05 * length * (1 if o.tx > xb else -1)
        left = arc_pts((xb - hw, yb - 3), (o.tx, tip_y), bend, 14)
        right = arc_pts((o.tx, tip_y), (xb + hw, yb - 3), -bend, 14)
        tail = left + right[1:]
        if whisper:
            cr.set_dash([2.2, 1.8])
        cr.set_line_width(lw)
        # outline of balloon and tail, then their insides on top: the joint opens
        path(curve)
        cr.set_source_rgb(*fill)
        cr.fill()
        path(tail)
        cr.fill()
        cr.set_source_rgb(*th.ink)
        path(curve)
        cr.stroke()
        path(left, False)
        cr.stroke()
        path(right, False)
        cr.stroke()
        cr.set_dash([])
        cr.set_source_rgb(*fill)
        inner = [(x + (0.8 if i < len(left) else -0.8), y) for i, (x, y) in enumerate(tail)]
        path(inner[:len(left) - 1] + inner[len(left) + 1:])
        cr.fill()
        self._lines(cr, b, o.x, o.y + G.BAL_PAD_Y, o.w, True, p)

    def name_tag(self, cr, nick, cx):
        st = self.fonts.small
        w = st.width(nick) + 6
        x = clamp(cx - w / 2, G.BORDER + 1, G.PW - G.BORDER - 1 - w)
        h = st.line_h + 1
        y = G.PH - G.BORDER - h - 1
        rounded_rect(cr, x, y, w, h, 3)
        cr.set_source_rgba(*self.theme.paper, 0.92)
        cr.fill_preserve()
        cr.set_source_rgb(*self.theme.tag)
        cr.set_line_width(0.6)
        cr.stroke()
        st.draw(cr, nick, x + 3, y + 0.5, self.theme.ink)

    def draw_background(self, cr, zoom):
        bg = self.lib.backgrounds.get(self.background)
        if not bg:
            return
        s = bg.surface()
        sw, sh = s.get_width(), s.get_height()
        z = max(1.0, zoom)
        fixed = G.PH - MAX_BODY_H          # this row stays put while zooming (AdjustArtToCoord)
        k = max(G.PW / sw, G.PH / sh)      # cover the panel, bottom and centre kept
        ox, oy = (G.PW - sw * k) / 2, G.PH - sh * k
        cr.save()
        cr.rectangle(0, 0, G.PW, G.PH)
        cr.clip()
        cr.translate(G.PW / 2, fixed)
        cr.scale(z, z)
        cr.translate(-G.PW / 2, -fixed)
        cr.translate(ox, oy)
        cr.scale(k, k)
        cr.set_source_surface(s, 0, 0)
        cr.get_source().set_filter(cairo.FILTER_GOOD)
        cr.paint()
        cr.restore()

    def draw_title(self, cr, p):
        th = self.theme
        cr.set_source_rgb(*th.paper)
        cr.paint()
        f = self.fonts
        y = 18
        f.title.draw(cr, p.title, (G.PW - f.title.width(p.title)) / 2, y, th.ink)
        y += f.title.line_h + 10
        star = tr("Starring")
        f.star.draw(cr, star, (G.PW - f.star.width(star)) / 2, y, th.ink)
        y += f.star.line_h + 8
        ICON, ROW = 22, 25
        max_w = max((f.star.width(n) for n, _ in p.stars), default=0)
        x0 = max(6, (G.PW - (ICON + 6 + max_w)) / 2)
        for nick, look in p.stars:
            if y + ROW > G.PH - 4:
                break
            self.draw_icon(cr, look, x0, y, ICON)
            f.star.draw(cr, nick, x0 + ICON + 6, y + (ICON - f.star.line_h) / 2, th.ink)
            y += ROW

    def draw_icon(self, cr, look, x, y, size):
        ch = self.lib.char(look)
        cr.save()
        cr.rectangle(x, y, size, size)
        cr.set_source_rgb(*self.theme.paper)
        cr.fill_preserve()
        cr.clip()
        if ch.simple or not ch.faces:
            pose = ch.resolve("neutral", "none", False)
            box = ch.box
            # head and shoulders of the body
            hh = max(10, pose.head_y - box[1]) * 1.25
            k = size / hh
            art.draw_pose(cr, pose, x + size / 2 - (pose.face_x - box[0]) * k, y + 1, box[2] * k, box[3] * k, False)
        else:
            face = ch.faces["neutral"]
            k = size / max(face.w, face.h)
            fp = art.Pose(ch, [face], face.fx, face.hy)
            # draw_pose maps the box; use the face's own rect as box
            saved = ch.box
            ch.box = (face.x, face.y, face.w, face.h)
            art.draw_pose(cr, fp, x + (size - face.w * k) / 2, y + (size - face.h * k) / 2, face.w * k, face.h * k,
                          False)
            ch.box = saved
        cr.restore()
        cr.rectangle(x, y, size, size)
        cr.set_source_rgb(*self.theme.ink)
        cr.set_line_width(0.8)
        cr.stroke()

    # ------------------------------------------------------------ panels
    def draw_panel(self, cr, p):
        """Draw p into (0, 0, PW, PH) of the current user space."""
        p.links = []
        self._base = tuple(cr.get_matrix())
        cr.save()
        cr.rectangle(0, 0, G.PW, G.PH)
        cr.clip()
        if p.kind == "title":
            self.draw_title(cr, p)
            cr.restore()
            return
        if p.kind == "image":
            self.draw_image(cr, p)
            cr.restore()
            self._frame(cr)
            return
        L, zoom = self.layout(p)
        th = self.theme
        if not th.invert:
            cr.set_source_rgb(1, 1, 1)
            cr.paint()
            self.draw_background(cr, zoom)
            for q in L:
                art.draw_pose(cr, q.pose, q.x, q.y, q.w, q.h, q.f < 0)
            tone(cr, th.ink, th.paper)
        else:
            # a dark strip: line-art backgrounds in negative, colour ones dimmed; the
            # characters keep their colours (a negative face looks wrong), only dimmed
            bg = self.lib.backgrounds.get(self.background) if self.lib else None
            cr.push_group()
            cr.set_source_rgb(1, 1, 1)
            cr.paint()
            self.draw_background(cr, zoom)
            if bg is None or bg.grey:
                cr.set_operator(cairo.OPERATOR_DIFFERENCE)
                cr.set_source_rgb(1, 1, 1)
                cr.paint()
                cr.set_operator(cairo.OPERATOR_OVER)
                tone(cr, th.paper, tuple(p + (i - p) * DARK_LINES for p, i in zip(th.paper, th.ink)))
            else:
                cr.set_operator(cairo.OPERATOR_MULTIPLY)
                cr.set_source_rgb(*(c * DARK_BG for c in th.ink))
                cr.paint()
            cr.pop_group_to_source()
            cr.paint()
            cr.push_group()
            for q in L:
                art.draw_pose(cr, q.pose, q.x, q.y, q.w, q.h, q.f < 0)
            figures = cr.pop_group()
            cr.push_group()
            cr.set_source(figures)
            cr.paint()
            cr.set_operator(cairo.OPERATOR_MULTIPLY)
            cr.set_source_rgb(*(c * DARK_FIGURES for c in th.ink))
            cr.mask(figures)
            cr.pop_group_to_source()
            cr.paint()
        _, pos = self.place_balloons(p, L)
        for i, b in enumerate(p.balloons):
            self.draw_balloon(cr, p, b, i, pos[i])
        if self.name_tags:
            for a, q in zip(p.actors, L):
                self.name_tag(cr, a.nick, q.x + q.w / 2)
        cr.restore()
        self._frame(cr)

    def _frame(self, cr):
        cr.rectangle(G.BORDER / 2, G.BORDER / 2, G.PW - G.BORDER, G.PH - G.BORDER)
        cr.set_source_rgb(*self.theme.ink)
        cr.set_line_width(G.BORDER)
        cr.stroke()

    def draw_image(self, cr, p):
        """A shared picture, fitted in the panel, with a caption naming who shared it."""
        th = self.theme
        cr.set_source_rgb(*th.paper)
        cr.paint()
        st = self.fonts.balloon
        cap = tr("{nick} shares:").format(nick=p.nick).upper()
        cap_h = st.line_h + 8
        box = (G.BORDER + 6, cap_h + 6, G.PW - 2 * G.BORDER - 12, G.PH - cap_h - 6 - G.BORDER - 6)
        pb = self.picture(p.url, p) if self.picture else None
        if pb:
            iw, ih = pb.get_width(), pb.get_height()
            k = min(box[2] / iw, box[3] / ih)
            w, h = iw * k, ih * k
            x, y = box[0] + (box[2] - w) / 2, box[1] + (box[3] - h) / 2
            cr.save()
            cr.translate(x, y)
            cr.scale(k, k)
            from gi.repository import Gdk
            Gdk.cairo_set_source_pixbuf(cr, pb, 0, 0)
            cr.get_source().set_filter(cairo.FILTER_GOOD)
            cr.paint()
            cr.restore()
            cr.rectangle(x, y, w, h)
            cr.set_source_rgb(*th.ink)
            cr.set_line_width(1)
            cr.stroke()
            self._record_link(cr, p, x, y, w, h, p.url)
        else:
            msg = (tr("Loading picture…") if pb is None else tr("No picture")).upper() if self.picture else ""
            cr.set_source_rgb(*th.tag)
            cr.set_dash([4, 3])
            cr.rectangle(*box)
            cr.set_line_width(1)
            cr.stroke()
            cr.set_dash([])
            if msg:
                st.draw(cr, msg, box[0] + (box[2] - st.width(msg)) / 2, box[1] + box[3] / 2 - st.line_h / 2, th.tag)
            self._record_link(cr, p, *box, p.url)
        # the caption box, as Comic Chat letters narration
        w = min(st.width(cap) + 12, G.PW - 2 * G.BORDER - 8)
        cr.rectangle(G.BORDER + 4, G.BORDER + 4, w, cap_h - 4)
        cr.set_source_rgb(*th.paper)
        cr.fill_preserve()
        cr.set_source_rgb(*th.ink)
        cr.set_line_width(1)
        cr.stroke()
        st.draw(cr, cap, G.BORDER + 10, G.BORDER + 6, th.ink)


# a dark strip: how bright the negative line art is (0 = paper, 1 = ink), and how much colour
# backgrounds and the characters are dimmed
DARK_LINES, DARK_BG, DARK_FIGURES = 0.6, 0.5, 0.92


def tone(cr, lo, hi):
    """Print what is drawn with this ink on this paper: v -> lo + v * (hi - lo), per channel."""
    if tuple(lo) == (0, 0, 0) and tuple(hi) == (1, 1, 1):
        return
    cr.save()
    cr.set_operator(cairo.OPERATOR_MULTIPLY)
    cr.set_source_rgb(*(max(0.0, min(1.0, (h - l) / (1 - l))) if l < 1 else 1.0 for l, h in zip(lo, hi)))
    cr.paint()
    cr.set_operator(cairo.OPERATOR_SCREEN)
    cr.set_source_rgb(*lo)
    cr.paint()
    cr.restore()


def rounded_rect(cr, x, y, w, h, r):
    cr.new_sub_path()
    cr.arc(x + w - r, y + r, r, -math.pi / 2, 0)
    cr.arc(x + w - r, y + h - r, r, 0, math.pi / 2)
    cr.arc(x + r, y + h - r, r, math.pi / 2, math.pi)
    cr.arc(x + r, y + r, r, math.pi, 3 * math.pi / 2)
    cr.close_path()


def bspline(p, steps):
    """Uniform cubic B-spline through the closed control polygon (CBeta in spline.cpp)."""
    n = len(p)
    out = []
    for i in range(n):
        p0, p1, p2, p3 = p[(i - 1) % n], p[i], p[(i + 1) % n], p[(i + 2) % n]
        for k in range(steps):
            t = k / steps
            t2, t3 = t * t, t * t * t
            b0 = (1 - t) ** 3 / 6
            b1 = (3 * t3 - 6 * t2 + 4) / 6
            b2 = (-3 * t3 + 3 * t2 + 3 * t + 1) / 6
            b3 = t3 / 6
            out.append((b0 * p0[0] + b1 * p1[0] + b2 * p2[0] + b3 * p3[0],
                        b0 * p0[1] + b1 * p1[1] + b2 * p2[1] + b3 * p3[1]))
    return out


def arc_pts(a, b, bend, steps):
    """Quadratic curve a -> b bulging sideways by bend."""
    mx, my = (a[0] + b[0]) / 2, (a[1] + b[1]) / 2
    dx, dy = b[0] - a[0], b[1] - a[1]
    d = max(1.0, math.hypot(dx, dy))
    c = (mx - dy / d * bend * 2, my + dx / d * bend * 2)
    out = []
    for k in range(steps + 1):
        t = k / steps
        u = 1 - t
        out.append((u * u * a[0] + 2 * u * t * c[0] + t * t * b[0], u * u * a[1] + 2 * u * t * c[1] + t * t * b[1]))
    return out
