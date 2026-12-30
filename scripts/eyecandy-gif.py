#!/usr/bin/env python3
"""Render eye-candy frame dumps (JSON) to GIFs.

The frames come from the testkit recorder
(`crates/hexe-tui/src/testkit/recorder.rs`), written by the ignored test
`record_eyecandy_frames`:

    HEXE_EYECANDY_FRAMES=/path/to/frames \
        cargo test -p hexe-tui record_eyecandy_frames -- --ignored

Usage (run Python isolated):

    python3 -I scripts/eyecandy-gif.py FRAMES.json OUT.gif
    python3 -I scripts/eyecandy-gif.py --side OFF.json ON.json OUT.gif

Options: --font-size N (default 13), --hold-ms N (the last frame's extra
time, default 900), --colors N (palette size, default 128), --sheet
I,J,K (instead of a GIF, write OUT as a PNG of frames I, J and K stacked,
for review).

Needs Pillow and DejaVu Sans Mono. Prints the GIF's duration and size.
"""

import argparse
import json
import os
import sys

from PIL import Image, ImageDraw, ImageFont

FONT_DIR = "/usr/share/fonts/truetype/dejavu"
FLAG_BOLD, FLAG_ITALIC, FLAG_UNDERLINE, FLAG_REVERSE, FLAG_DIM = 1, 2, 4, 8, 16


def fonts(size):
    """Regular, bold, italic and bold italic DejaVu Sans Mono."""
    names = {
        0: "DejaVuSansMono.ttf",
        FLAG_BOLD: "DejaVuSansMono-Bold.ttf",
        FLAG_ITALIC: "DejaVuSansMono-Oblique.ttf",
        FLAG_BOLD | FLAG_ITALIC: "DejaVuSansMono-BoldOblique.ttf",
    }
    return {k: ImageFont.truetype(os.path.join(FONT_DIR, v), size) for k, v in names.items()}


def rgb(hexcolor):
    h = hexcolor.lstrip("#")
    return tuple(int(h[i : i + 2], 16) for i in (0, 2, 4))


def dim(c, bg):
    return tuple((a + b) // 2 for a, b in zip(c, bg))


class Renderer:
    """Draws one frame of cells to an RGB image."""

    def __init__(self, size):
        self.fonts = fonts(size)
        box = self.fonts[0].getbbox("M")
        self.cw = self.fonts[0].getlength("M")
        self.cw = int(round(self.cw))
        ascent, descent = self.fonts[0].getmetrics()
        self.ch = ascent + descent
        self.ascent = ascent
        del box

    def frame(self, rows, cols, nrows):
        img = Image.new("RGB", (cols * self.cw, nrows * self.ch))
        d = ImageDraw.Draw(img)
        for y, row in enumerate(rows):
            for x, (sym, fg, bg, flags) in enumerate(row):
                fg, bg = rgb(fg), rgb(bg)
                if flags & FLAG_REVERSE:
                    fg, bg = bg, fg
                if flags & FLAG_DIM:
                    fg = dim(fg, bg)
                px, py = x * self.cw, y * self.ch
                d.rectangle([px, py, px + self.cw - 1, py + self.ch - 1], fill=bg)
                if sym and sym != " ":
                    font = self.fonts[flags & (FLAG_BOLD | FLAG_ITALIC)]
                    d.text((px, py), sym, font=font, fill=fg)
                if flags & FLAG_UNDERLINE:
                    uy = py + self.ascent + 1
                    d.line([px, uy, px + self.cw - 1, uy], fill=fg)
        return img


def load(path):
    with open(path, encoding="utf-8") as f:
        return json.load(f)


def palette_of(images, colors):
    """One palette for every frame (sampled), so colours never flicker."""
    step = max(1, len(images) // 24)
    sample = images[::step]
    w, h = sample[0].size
    sheet = Image.new("RGB", (w, h * len(sample)))
    for i, im in enumerate(sample):
        sheet.paste(im, (0, i * h))
    return sheet.quantize(colors=colors, method=Image.Quantize.MEDIANCUT)


def write_gif(images, fps, hold_ms, colors, out):
    pal = palette_of(images, colors)
    frames = [im.quantize(palette=pal, dither=Image.Dither.NONE) for im in images]
    # A GIF counts in 10 ms: carry the rest, so 30 fps stays 30 fps.
    at = [int(round(i * 100 / fps)) * 10 for i in range(len(frames) + 1)]
    durations = [b - a for a, b in zip(at, at[1:])]
    durations[-1] += hold_ms
    frames[0].save(
        out,
        save_all=True,
        append_images=frames[1:],
        duration=durations,
        loop=0,
        optimize=True,
        disposal=1,
    )
    total = sum(durations) / 1000
    size = os.path.getsize(out)
    print(f"{out}: {len(frames)} frames, {total:.1f} s, {size / 1e6:.2f} MB")


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("inputs", nargs="+", help="FRAMES.json [FRAMES.json] OUT.gif")
    ap.add_argument("--side", action="store_true", help="two inputs side by side")
    ap.add_argument("--font-size", type=int, default=13)
    ap.add_argument("--hold-ms", type=int, default=900)
    ap.add_argument("--colors", type=int, default=128)
    ap.add_argument("--sheet", help="frame indexes: a PNG of them stacked")
    a = ap.parse_args()
    *ins, out = a.inputs
    if len(ins) != (2 if a.side else 1):
        ap.error("one input, or two with --side")
    r = Renderer(a.font_size)
    dumps = [load(p) for p in ins]
    fps = dumps[0]["fps"]
    if a.side:
        left, right = dumps
        gap = 2 * r.cw
        n = min(len(left["frames"]), len(right["frames"]))
        bg = rgb(left["bg"])
        images = []
        for i in range(n):
            li = r.frame(left["frames"][i], left["cols"], left["rows"])
            ri = r.frame(right["frames"][i], right["cols"], right["rows"])
            im = Image.new("RGB", (li.width + gap + ri.width, max(li.height, ri.height)), dim(bg, (0, 0, 0)))
            im.paste(li, (0, 0))
            im.paste(ri, (li.width + gap, 0))
            images.append(im)
    else:
        d = dumps[0]
        images = [r.frame(f, d["cols"], d["rows"]) for f in d["frames"]]
    if not images:
        sys.exit("no frames")
    if a.sheet:
        picks = [images[min(int(i), len(images) - 1)] for i in a.sheet.split(",")]
        w, h = picks[0].size
        sheet = Image.new("RGB", (w, (h + 4) * len(picks)), (255, 255, 255))
        for i, im in enumerate(picks):
            sheet.paste(im, (0, i * (h + 4)))
        sheet.save(out)
        print(f"{out}: frames {a.sheet}")
        return
    write_gif(images, fps, a.hold_ms, a.colors, out)


if __name__ == "__main__":
    main()
