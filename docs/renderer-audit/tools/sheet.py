#!/usr/bin/env python3
"""Contact sheet per case, for looking at every step of a case at once.

usage: sheet.py RUN_DIR OUT_DIR [ID ...]  -> OUT_DIR/<id>.png
Tiles (in order, when present): before, during, overlay, closed-0.3s, scrolled,
away, back-0.3s, end, terminal (final). Each tile is scaled to 640 px wide and
labelled; the last tile is the pane's top-left at 1:1. The sheets are for viewing only (not evidence); keep them out of the run.
"""
import glob
import os
import sys

from PIL import Image, ImageDraw

STEPS = ["before", "t0.1s", "t0.3s", "t1s", "during", "overlay", "closed-0.3s", "scrolled", "away", "back-0.3s", "end",
         # run 5 steps
         "back-0.1s", "back-1s", "zoom-t1s", "zoom-t3s", "zoomed", "out-0.4s", "out-t1s", "t3s", "overlay-3s",
         "closed-1s", "right", "down-0s", "down-0.6s", "up-0.1s", "up-0.5s",
         "terminal"]


def sheet(run_dir, out_dir, cid, tile_w=640):
    tiles = []
    # run 4: scroll_timed steps (<id>__s<i>-<name>.png; the -first frames too)
    steps = list(STEPS)
    extra = sorted(os.path.basename(f)[len(cid) + 2:-4] for f in glob.glob(os.path.join(run_dir, f"{cid}__s[0-9]-*.png")))
    steps[-1:-1] = extra
    for st in steps:
        p = os.path.join(run_dir, f"{cid}__{st}.png")
        if os.path.exists(p):
            im = Image.open(p).convert("RGB")
            h = int(im.size[1] * tile_w / im.size[0])
            tiles.append((st, im.resize((tile_w, h), Image.LANCZOS)))
    p = os.path.join(run_dir, f"{cid}__pane.png")
    if os.path.exists(p):  # the pane's top-left at 1:1, for judging legibility
        im = Image.open(p).convert("RGB")
        tiles.append(("pane 1:1 (top-left)", im.crop((0, 0, min(im.size[0], tile_w),
                                                       min(im.size[1], 400)))))
    if not tiles:
        return None
    cols = 1 if len(tiles) == 1 else (3 if len(tiles) > 4 else 2)
    rows = (len(tiles) + cols - 1) // cols
    th = max(t[1].size[1] for t in tiles) + 18
    out = Image.new("RGB", (cols * (tile_w + 6), rows * th), (255, 0, 0))
    d = ImageDraw.Draw(out)
    for i, (st, im) in enumerate(tiles):
        x, y = (i % cols) * (tile_w + 6), (i // cols) * th
        d.rectangle([x, y, x + tile_w, y + 17], fill=(0, 0, 0))
        d.text((x + 4, y + 3), f"{cid} :: {st}", fill=(255, 255, 0))
        out.paste(im, (x, y + 18))
    dst = os.path.join(out_dir, f"{cid}.png")
    out.save(dst)
    return dst


def main():
    run_dir, out_dir = sys.argv[1], sys.argv[2]
    os.makedirs(out_dir, exist_ok=True)
    ids = sys.argv[3:] or sorted({os.path.basename(f).split("__notes.txt")[0]
                                  for f in glob.glob(os.path.join(run_dir, "*__notes.txt"))})
    for cid in ids:
        r = sheet(run_dir, out_dir, cid)
        if r:
            print(r)


if __name__ == "__main__":
    main()
