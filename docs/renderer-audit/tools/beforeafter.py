#!/usr/bin/env python3
"""beforeafter.py OUT_DIR : side-by-side PNGs for the final report (run 6):
run-1 shot | run-6 shot of the same case id and step | Chromium truth (run-6 truth-dpr1).
Each panel is scaled to the same height and labelled. Case list below (worst run-1 FAILs, one per
defect D1-D8)."""
import os
import sys

from PIL import Image, ImageDraw, ImageFont

AUD = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")
CASES = [  # (file name, defect, case id, step)
    ("D1-relative-image-url", "D1", "kitty__1080p__font8__notmux__image__tabswitch__cellsmall", "terminal"),
    ("D2-cell_px-trusted", "D2", "foot__small__font8__notmux__login__overlay__cellmax", "before"),
    ("D3-no-chromium-under-tmux", "D3", "kitty__small__font8__tmux-passthrough__text__default__default", "terminal"),
    ("D4-kitty-in-tmux-placement", "D4", "kitty__1080p__font20__tmux-passthrough__login__resize_live__fkitty", "before"),
    ("D5-overlay-stripes", "D5", "xterm__1080p__font20__notmux__table__overlay__to30", "overlay"),
    ("D6-sixel-palette", "D6", "xterm__1080p__font11__tmux-plain__table__resize_live__fsixel", "terminal"),
    ("D7-resize-spinner", "D7", "foot__1080p__font11__notmux__image__resize_live__to30", "during"),
    ("D8-scaling-aspect", "D8", "wezterm__1080p__font8__notmux__table__resize_live__fiterm2-cellmax", "pane"),
]
H = 720


def font(sz):
    for p in ("/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",):
        if os.path.exists(p):
            return ImageFont.truetype(p, sz)
    return ImageFont.load_default()


def panel(path, label):
    im = Image.open(path).convert("RGB")
    w = int(im.size[0] * H / im.size[1])
    im = im.resize((max(1, w), H), Image.LANCZOS)
    out = Image.new("RGB", (im.size[0], H + 34), (30, 30, 30))
    out.paste(im, (0, 34))
    ImageDraw.Draw(out).text((8, 6), label, fill=(255, 220, 0), font=font(20))
    return out


def main():
    out_dir = os.path.abspath(sys.argv[1])
    os.makedirs(out_dir, exist_ok=True)
    for name, d, cid, step in CASES:
        r1 = os.path.join(AUD, "run-1", f"{cid}__{step}.png")
        r6 = os.path.join(AUD, "run-6", f"{cid}__{step}.png")
        tr = os.path.join(AUD, "run-6", f"{cid}__truth-dpr1.png")
        ps = [panel(r1, f"run 1 · {step}"), panel(r6, f"run 6 · {step}"), panel(tr, "Chromium truth (DPR 1)")]
        W = sum(p.size[0] for p in ps) + 16 * (len(ps) - 1)
        o = Image.new("RGB", (W, H + 34 + 40), (60, 0, 0))
        ImageDraw.Draw(o).text((8, 8), f"{d} · {cid}", fill=(255, 255, 255), font=font(22))
        x = 0
        for p in ps:
            o.paste(p, (x, 40))
            x += p.size[0] + 16
        if o.size[0] > 3600:
            k = 3600 / o.size[0]
            o = o.resize((3600, int(o.size[1] * k)), Image.LANCZOS)
        dst = os.path.join(out_dir, f"{name}.png")
        o.quantize(256, method=Image.Quantize.MEDIANCUT).save(dst, optimize=True)
        print(dst, o.size)


if __name__ == "__main__":
    main()
