#!/usr/bin/env python3
"""Pane geometry, ground truth and metrics for one capture.

Geometry comes from the aspect marker every test page carries: a 120x120 CSS px
magenta square whose right edge is 8 CSS px from the page's right edge and whose
top is 8 CSS px below the page top. From its on-screen box:
  scale sx, sy   = box w / 120, box h / 120   (aspect = sx / sy, ideal 1.0)
  page right     = box right + 8 sx
  page left      = scan left along CSS y~2 until the page background ends
  page top       = box top - 8 sy
  W (CSS px)     = (right - left) / sx        (the viewport HEXE used)
  pane bottom    = scan down at CSS x~2 until HEXE's own background
"""
import json
import os
import sys
import subprocess

from PIL import Image, ImageFilter, ImageStat

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import ralib as R  # noqa: E402


def is_magenta(p):
    r, g, b = p[:3]
    return r > 190 and b > 190 and g < 90


def find_marker(im):
    """Box (l, t, r, b) inclusive of the top-most magenta cluster, or None."""
    w, h = im.size
    px = im.load()
    step = 1
    rows = []
    for y in range(0, h, step):
        xs = [x for x in range(0, w, 1) if is_magenta(px[x, y])] if y % 1 == 0 else []
        if len(xs) >= 3:
            rows.append((y, min(xs), max(xs)))
        elif rows:
            break
    if not rows or len(rows) < 3:
        return None
    t, b = rows[0][0], rows[-1][0]
    l = min(r[1] for r in rows)
    r_ = max(r[2] for r in rows)
    return (l, t, r_, b)


def color_close(a, b, tol):
    return all(abs(int(x) - int(y)) <= tol for x, y in zip(a[:3], b[:3]))


def hexe_bg(im, cell_w):
    """Most common colour in the left rail column (HEXE's own background)."""
    w, h = im.size
    box = (max(1, cell_w), h // 3, max(2, cell_w * 3), 2 * h // 3)
    reg = im.crop(box).convert("RGB")
    colors = reg.getcolors(reg.size[0] * reg.size[1]) or [(0, (0, 0, 0))]
    return max(colors)[1]


def geometry(im, cell=(9, 18)):
    """Locate the rendered page in a screenshot. Returns dict or None."""
    im = im.convert("RGB")
    m = find_marker(im)
    if not m:
        return None
    l, t, r, b = m
    mw, mh = r - l + 1, b - t + 1
    sx, sy = mw / 120.0, mh / 120.0
    px = im.load()
    W, H = im.size
    right = min(W - 1, int(round(r + 8 * sx)))
    top = max(0, int(round(t - 8 * sy)))
    # left: scan along CSS y=3 from just left of the marker
    y = min(H - 1, max(0, int(round(top + 3 * sy))))
    ref = px[max(0, l - 2), y]
    x = l - 2
    miss = 0
    left = x
    while x > 0:
        if color_close(px[x, y], ref, 6):
            left = x
            miss = 0
        else:
            miss += 1
            if miss > max(3, cell[0]):
                break
        x -= 1
    bg = hexe_bg(im, cell[0])
    # bottom: first row below the marker where most of the page span is HEXE's background
    xs = list(range(left, right + 1, 3))
    bottom = H - 1
    for yy in range(b, H):
        n = sum(1 for x in xs if color_close(px[x, yy], bg, 3))
        if n > 0.5 * len(xs):
            bottom = yy - 1
            break
    wcss = (right - left + 1) / sx
    return {"marker": [l, t, r, b], "marker_wh": [mw, mh], "sx": round(sx, 4), "sy": round(sy, 4),
            "aspect": round(mw / mh, 4), "pane": [left, top, right, bottom],
            "W_css_est": round(wcss, 1), "hexe_bg": list(bg)}


def crop(src, box, dst):
    l, t, r, b = box
    Image.open(src).convert("RGB").crop((l, t, r + 1, b + 1)).save(dst, optimize=True)
    return dst


def truth(url, w, h, dst, dpr, scratch):
    """Chromium ground truth at viewport w x h CSS px and device scale dpr."""
    prof = os.path.join(scratch, f"truth-profile-{dpr}")
    os.makedirs(prof, exist_ok=True)
    argv = ["chromium", "--headless=new", "--hide-scrollbars", "--force-color-profile=srgb",
            "--no-first-run", "--disable-gpu", f"--user-data-dir={prof}",
            f"--window-size={int(w)},{int(h)}", f"--force-device-scale-factor={dpr}",
            "--virtual-time-budget=3000", f"--screenshot={dst}", url]
    r = subprocess.run(argv, env=R.clean_env(HOME=scratch), capture_output=True, text=True,
                       timeout=90)
    if not os.path.exists(dst):
        raise RuntimeError("truth screenshot failed: " + r.stderr[-400:])
    return dst


def edge_energy(im):
    g = im.convert("L").filter(ImageFilter.FIND_EDGES)
    # drop the 1 px border FIND_EDGES invents
    g = g.crop((1, 1, g.size[0] - 1, g.size[1] - 1))
    return ImageStat.Stat(g).mean[0]


def im_metric(a, b, metric):
    r = subprocess.run(["compare", "-metric", metric, a, b, "null:"], capture_output=True,
                       text=True)
    out = (r.stderr or r.stdout).strip()
    try:
        # IM7 prints "value" (SSIM) or "dB (normalized)" (PSNR): keep the first number
        v = out.split()[0]
        return float(v) if v not in ("inf", "1.#INF") else 999.0
    except (ValueError, IndexError):
        return None


def metrics(pane_png, truth1, truth2, scratch):
    """SSIM / PSNR / sharpness of the pane against the truths."""
    p = Image.open(pane_png).convert("RGB")
    t1 = Image.open(truth1).convert("RGB")
    t2 = Image.open(truth2).convert("RGB")
    out = {}
    # 1) pane resampled to the DPR-1 truth size (CSS px)
    a = os.path.join(scratch, "m_pane_at_css.png")
    p.resize(t1.size, Image.LANCZOS).save(a)
    out["ssim_vs_dpr1"] = im_metric(a, truth1, "SSIM")
    out["psnr_vs_dpr1"] = im_metric(a, truth1, "PSNR")
    # 2) ideal at the shown size: DPR-2 truth downscaled to the pane's pixel size
    ideal = t2.resize(p.size, Image.LANCZOS)
    b = os.path.join(scratch, "m_ideal_at_pane.png")
    c = os.path.join(scratch, "m_pane.png")
    ideal.save(b)
    p.save(c)
    out["ssim_vs_ideal"] = im_metric(c, b, "SSIM")
    out["psnr_vs_ideal"] = im_metric(c, b, "PSNR")
    ep, ei = edge_energy(p), edge_energy(ideal)
    out["edge_pane"] = round(ep, 3)
    out["edge_ideal"] = round(ei, 3)
    out["sharpness_ratio"] = round(ep / ei, 3) if ei else None
    # distinct colours (Sixel / half-block palette loss)
    out["colors_pane"] = len(p.getcolors(1 << 24) or [])
    out["colors_ideal"] = len(ideal.getcolors(1 << 24) or [])
    return out


if __name__ == "__main__":
    import sys
    g = geometry(Image.open(sys.argv[1]))
    print(json.dumps(g, indent=1))
