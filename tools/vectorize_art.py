#!/usr/bin/env python3
"""Turn the Comic Chat bitmaps into resolution-independent SVGs with potrace.

Input: an art/ folder as made by cyd-comicchat's tools/avb2png.py
(art/characters/<name>/{f_,t_,b_}<pose>.png + *_aura.png + parts.txt,
art/backgrounds/<name>.png). Output: the same layout with .svg files, in
source-pixel coordinates (viewBox = the bitmap size), so the app can draw
them at any size and they stay sharp.

How: the opaque pixels of a picture are split per colour. The colours are
stacked from the biggest area to the smallest, with dark ink last, and every
layer is traced as the union of its own colour and all colours above it, so
layers overlap instead of leaving hairline gaps between them. The aura
(white halo) is traced on its own, so the app can draw all auras of a pose
before its parts, as Comic Chat did.

  python3 tools/vectorize_art.py SRC_ART_DIR DEST_ART_DIR [--only NAME ...]
"""
import argparse, os, re, shutil, subprocess, sys, tempfile
from concurrent.futures import ProcessPoolExecutor
import numpy as np
from PIL import Image

POTRACE = ["potrace", "-b", "svg", "--flat", "-u", "8", "-t", "1", "-a", "1.0", "-O", "0.3"]


def trace(mask, tmpdir, tag, up=1):
    """Trace a boolean mask (up = how many times larger than the picture it is);
    returns a group transform and SVG path data in picture pixels (y down)."""
    # potrace wants black = foreground
    img = Image.fromarray(np.where(mask, 0, 255).astype(np.uint8), "L").convert("1")
    pbm = os.path.join(tmpdir, tag + ".pbm")
    img.save(pbm)
    out = subprocess.run(POTRACE + ["-o", "-", pbm], capture_output=True, text=True, check=True).stdout
    m = re.search(r'<g transform="translate\(([-\d.]+),([-\d.]+)\) scale\(([-\d.]+),([-\d.]+)\)"', out)
    paths = re.findall(r'<path d="([^"]*)"', out)
    if not m or not paths:
        return None
    tx, ty, sx, sy = (float(v) / up for v in m.groups())
    return tx, ty, sx, sy, " ".join(" ".join(p.split()) for p in paths)


def group(t, fill):
    tx, ty, sx, sy, d = t
    return (f'<g transform="translate({tx:g},{ty:g}) scale({sx:g},{sy:g})" fill="{fill}">'
            f'<path fill-rule="evenodd" d="{d}"/></g>')


def colour_layers(rgba, max_colours=40):
    """[(hex colour, mask)] bottom to top; the masks are cumulative."""
    alpha = rgba[..., 3] > 127
    if not alpha.any():
        return []
    rgb = rgba[..., :3]
    cols, inv, counts = np.unique(rgb[alpha].reshape(-1, 3), axis=0, return_inverse=True, return_counts=True)
    if len(cols) > max_colours:          # photo-like: reduce the palette first
        im = Image.fromarray(rgb.astype(np.uint8), "RGB").quantize(max_colours, method=Image.Quantize.MEDIANCUT,
                                                                   dither=Image.Dither.NONE).convert("RGB")
        rgb = np.asarray(im)
        cols, inv, counts = np.unique(rgb[alpha].reshape(-1, 3), axis=0, return_inverse=True, return_counts=True)
    lum = cols @ np.array([0.299, 0.587, 0.114])
    # big areas first; the darkest ink always on top (it carries the drawing)
    order = sorted(range(len(cols)), key=lambda i: (lum[i] < 60, -counts[i]))
    rank = np.empty(len(cols), int)
    for r, i in enumerate(order):
        rank[i] = r
    full = np.full(alpha.shape, -1, int)
    full[alpha] = rank[inv.ravel()]
    out = []
    for r, i in enumerate(order):
        mask = full >= r
        c = cols[i]
        out.append(("#%02x%02x%02x" % tuple(int(v) for v in c), mask))
    return out


def components(mask):
    """8-connected parts of a boolean mask: [(ys, xs)]."""
    seen = np.zeros_like(mask, bool)
    h, w = mask.shape
    out = []
    for y0, x0 in zip(*np.nonzero(mask)):
        if seen[y0, x0]:
            continue
        stack, ys, xs = [(y0, x0)], [], []
        seen[y0, x0] = True
        while stack:
            y, x = stack.pop()
            ys.append(y)
            xs.append(x)
            for dy in (-1, 0, 1):
                for dx in (-1, 0, 1):
                    yy, xx = y + dy, x + dx
                    if 0 <= yy < h and 0 <= xx < w and mask[yy, xx] and not seen[yy, xx]:
                        seen[yy, xx] = True
                        stack.append((yy, xx))
        out.append((np.array(ys), np.array(xs)))
    return out


def drop_edge_junk(rgba):
    """Some original bitmaps carry stray pixels along their top or right edge
    (thin lines a few pixels high). Remove thin bits that touch the border."""
    rgba = rgba.copy()
    alpha = rgba[..., 3] > 127
    h, w = alpha.shape
    for ys, xs in components(alpha):
        bh, bw = ys.max() - ys.min() + 1, xs.max() - xs.min() + 1
        m = 8
        at_edge = ys.min() < m or xs.min() < m or ys.max() >= h - m or xs.max() >= w - m
        if at_edge and (min(bh, bw) <= 4 or len(ys) < 12):
            rgba[ys, xs, 3] = 0
    return rgba


def smooth_up(mask, up=4):
    """Upsample a mask with bicubic filtering, so its outline runs between pixels."""
    h, w = mask.shape
    big = Image.fromarray(np.where(mask, 255, 0).astype(np.uint8), "L").resize((w * up, h * up),
                                                                             Image.Resampling.BICUBIC)
    return np.asarray(big) > 127


def svg_doc(w, h, body):
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">'
            + body + "</svg>\n")


def grey_ink(rgba, up=4):
    """Anti-aliased black-on-white art: the ink as a mask, upsampled so the
    grey edge pixels place the outline between pixels."""
    a = rgba[..., 3].astype(np.float32) / 255
    lum = rgba[..., :3].astype(np.float32) @ np.array([0.299, 0.587, 0.114], np.float32)
    ink = (255 - lum) * a                                  # 255 = full ink
    h, w = ink.shape
    big = Image.fromarray(ink.astype(np.uint8), "L").resize((w * up, h * up), Image.Resampling.BICUBIC)
    return np.asarray(big) > 127


def vectorize_picture(src, dst, max_colours=16):
    rgba = drop_edge_junk(np.asarray(Image.open(src).convert("RGBA")))
    h, w = rgba.shape[:2]
    rgb = rgba[..., :3][rgba[..., 3] > 127].astype(int)
    grey = len(rgb) and (rgb.max(1) - rgb.min(1)).max() < 24
    if grey and len(np.unique(rgb, axis=0)) > 2:
        # the white of the drawing goes under the ink: it hides the parts
        # drawn before this one (a face over its torso), as in Comic Chat
        with tempfile.TemporaryDirectory() as tmp:
            paper = trace(smooth_up(rgba[..., 3] > 127), tmp, "paper", up=4)
            t = trace(grey_ink(rgba), tmp, "ink", up=4)
        body = (group(paper, "#ffffff") if paper else "") + (group(t, "#000000") if t else "")
        with open(dst, "w") as f:
            f.write(svg_doc(w, h, body))
        return
    with tempfile.TemporaryDirectory() as tmp:
        body = []
        for k, (fill, mask) in enumerate(colour_layers(rgba, max_colours)):
            t = trace(smooth_up(mask), tmp, "l%d" % k, up=4)
            if t:
                body.append(group(t, fill))
    with open(dst, "w") as f:
        f.write(svg_doc(w, h, "".join(body)))


def vectorize_aura(src, dst):
    a = np.asarray(Image.open(src).convert("L"))
    a = drop_edge_junk(np.dstack([a, a, a, a]))[..., 3] > 127
    h, w = a.shape
    with tempfile.TemporaryDirectory() as tmp:
        t = trace(a, tmp, "aura")
    with open(dst, "w") as f:
        f.write(svg_doc(w, h, group(t, "#ffffff") if t else ""))


def vectorize_background(src, dst_png, height=1400):
    """Backgrounds, as a PNG about `height` px high (ample for any panel).
    Black-and-white pen drawings (field, room, pastoral) are traced like the
    characters and rendered anti-aliased by potrace, so the hatching gets
    crisp. The colour ones are dithered paintings: tracing makes them worse,
    so they get a Lanczos resample with a light unsharp mask."""
    from PIL import ImageFilter
    im = Image.open(src).convert("RGB")
    w, h = im.size
    scale = max(1, round(height / h))
    a = np.asarray(im).astype(int)
    if (a.max(2) - a.min(2)).max() < 24 and len(np.unique(a.reshape(-1, 3), axis=0)) > 1:
        # ink density, upsampled; then stacked thresholds: light strokes stay light
        lum = a[..., 0].astype(np.float32)
        ink = Image.fromarray((255 - lum).astype(np.uint8), "L").resize((w * scale, h * scale),
                                                                         Image.Resampling.BICUBIC)
        ink = np.asarray(ink)
        out = np.full(ink.shape, 255.0, np.float32)
        with tempfile.TemporaryDirectory() as tmp:
            for k, (level, grey) in enumerate(((40, 200), (100, 130), (170, 0))):
                pbm = os.path.join(tmp, "l%d.pbm" % k)
                Image.fromarray(np.where(ink > level, 0, 255).astype(np.uint8), "L").convert("1").save(pbm)
                pgm = os.path.join(tmp, "l%d.pgm" % k)
                subprocess.run(["potrace", "-g", "-t", "1", "-a", "1.0", "-O", "0.3", "-o", pgm, pbm], check=True)
                cov = 1 - np.asarray(Image.open(pgm).convert("L"), np.float32)[: h * scale, : w * scale] / 255
                out = out * (1 - cov) + grey * cov
        ink = np.clip(out + 0.5, 0, 255).astype(np.uint8)
        Image.fromarray(ink, "L").save(dst_png, optimize=True)
        return
    big = im.resize((w * scale, h * scale), Image.Resampling.LANCZOS)
    big = big.filter(ImageFilter.UnsharpMask(radius=2 * scale / 3, percent=60, threshold=2))
    big.save(dst_png, optimize=True)


def job(j):
    kind, src, *rest = j
    try:
        {"pic": vectorize_picture, "aura": vectorize_aura, "bg": vectorize_background}[kind](src, *rest)
        return None
    except Exception as e:  # report and go on
        return f"{src}: {e}"


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("src")
    ap.add_argument("dst")
    ap.add_argument("--only", nargs="*")
    ap.add_argument("--backgrounds", help="folder with the backgrounds at their native size "
                    "(avb2png.py --art DIR *.bgb); default SRC/backgrounds")
    ap.add_argument("-j", type=int, default=os.cpu_count())
    a = ap.parse_args()
    jobs = []
    cdir = os.path.join(a.src, "characters")
    for name in sorted(os.listdir(cdir)):
        if a.only and name not in a.only:
            continue
        sd, dd = os.path.join(cdir, name), os.path.join(a.dst, "characters", name)
        os.makedirs(dd, exist_ok=True)
        for fn in sorted(os.listdir(sd)):
            s = os.path.join(sd, fn)
            if fn.endswith(".txt"):
                shutil.copy(s, os.path.join(dd, fn))
            elif fn.endswith("_aura.png"):
                jobs.append(("aura", s, os.path.join(dd, fn[:-4] + ".svg")))
            elif fn.endswith(".png"):
                jobs.append(("pic", s, os.path.join(dd, fn[:-4] + ".svg")))
    bdir = a.backgrounds or os.path.join(a.src, "backgrounds")
    if os.path.isdir(bdir) and not a.only:
        os.makedirs(os.path.join(a.dst, "backgrounds"), exist_ok=True)
        for fn in sorted(os.listdir(bdir)):
            if fn.endswith(".png"):
                jobs.append(("bg", os.path.join(bdir, fn), os.path.join(a.dst, "backgrounds", fn)))
        bt = os.path.join(a.src, "background.txt")
        if os.path.exists(bt):
            shutil.copy(bt, os.path.join(a.dst, "background.txt"))
    with ProcessPoolExecutor(a.j) as ex:
        errs = [e for e in ex.map(job, jobs, chunksize=4) if e]
    for e in errs:
        print(e, file=sys.stderr)
    print(f"{len(jobs) - len(errs)} files written to {a.dst}")


if __name__ == "__main__":
    main()
