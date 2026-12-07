#!/usr/bin/env python3
"""Side-by-side evidence: pane (left) | ideal = DPR-2 truth scaled to the pane size (right).

usage: compare_strip.py RUN_DIR [ID ...]   -> <id>__compare.png (top 480 px, 1:1)
"""
import glob
import os
import sys

from PIL import Image, ImageDraw


def strip(run_dir, cid, h=480):
    p = os.path.join(run_dir, f"{cid}__pane.png")
    t2 = os.path.join(run_dir, f"{cid}__truth-dpr2.png")
    if not (os.path.exists(p) and os.path.exists(t2)):
        return None
    pane = Image.open(p).convert("RGB")
    ideal = Image.open(t2).convert("RGB").resize(pane.size, Image.LANCZOS)
    w = min(pane.size[0], 960)
    hh = min(h, pane.size[1])
    out = Image.new("RGB", (2 * w + 6, hh + 16), (255, 0, 0))
    out.paste(pane.crop((0, 0, w, hh)), (0, 16))
    out.paste(ideal.crop((0, 0, w, hh)), (w + 6, 16))
    d = ImageDraw.Draw(out)
    d.rectangle([0, 0, out.size[0], 15], fill=(0, 0, 0))
    d.text((4, 2), "HEXE pane (1:1)", fill=(255, 255, 255))
    d.text((w + 10, 2), "ideal: Chromium DPR2 scaled to pane size", fill=(255, 255, 255))
    dst = os.path.join(run_dir, f"{cid}__compare.png")
    out.save(dst, optimize=True)
    return dst


def main():
    run_dir = sys.argv[1]
    ids = sys.argv[2:] or sorted({os.path.basename(f).split("__pane.png")[0]
                                  for f in glob.glob(os.path.join(run_dir, "*__pane.png"))})
    for cid in ids:
        r = strip(run_dir, cid)
        if r:
            print(r)


if __name__ == "__main__":
    main()
