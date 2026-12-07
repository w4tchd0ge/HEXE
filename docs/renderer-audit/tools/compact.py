#!/usr/bin/env python3
"""compact.py RUN_DIR OUT.png TILE_W ID... : one row per case: every step shot (scaled) +
pane 1:1 top-left crop. For viewing only. (Run 5 scratch tool, kept in tools/ since run 6;
run 6 adds the pan steps `p<i>-<name>`, `-first` frames only with FIRST=1, PER=n tiles per line.)"""
import glob
import os
import sys

from PIL import Image, ImageDraw

run, out, tw, ids = sys.argv[1], sys.argv[2], int(sys.argv[3]), sys.argv[4:]
ORDER = ["before", "during", "t0.1s", "t0.3s", "t1s", "t3s", "away", "back-0.1s", "back-0.3s", "back-1s",
         "zoom-t1s", "zoom-t3s", "zoomed", "out-0.4s", "out-t1s", "overlay", "overlay-3s", "closed-0.3s",
         "closed-1s", "scrolled", "panned", "right", "down-0s", "down-0.6s", "up-0.1s", "up-0.5s", "end"]
rows = []
for cid in ids:
    tiles = []
    steps = list(ORDER)
    steps += sorted(os.path.basename(f)[len(cid) + 2:-4] for f in glob.glob(os.path.join(run, f"{cid}__[sp][0-9]-*.png")))
    if not os.environ.get("FIRST"):  # run 6: the `-first` frames only on request
        steps = [s_ for s_ in steps if not s_.endswith("-first")]
    steps.append("terminal")
    for st in steps:
        p = os.path.join(run, f"{cid}__{st}.png")
        if os.path.exists(p):
            im = Image.open(p).convert("RGB")
            w_ = tw * 2 if st == "terminal" else tw
            tiles.append((st, im.resize((w_, int(im.size[1] * w_ / im.size[0])), Image.LANCZOS)))
    p = os.path.join(run, f"{cid}__pane.png")
    if os.path.exists(p):
        im = Image.open(p).convert("RGB")
        tiles.append(("pane1:1", im.crop((0, 0, min(im.size[0], tw * 2), min(im.size[1], int(tw * 0.75))))))
    rows.append((cid, tiles))
per = int(os.environ.get("PER", "3"))
W = per * (tw + 4) + tw * 4 + 8
img_rows = []
for cid, tiles in rows:
    lines = [tiles[i:i + per + 1] for i in range(0, len(tiles), per + 1)] or [[]]
    for li, line in enumerate(lines):
        h = max((t[1].size[1] for t in line), default=20) + 14
        r = Image.new("RGB", (W, h), (60, 0, 0))
        d = ImageDraw.Draw(r)
        x = 0
        for st, im in line:
            r.paste(im, (x, 14))
            d.text((x + 2, 1), (cid if li == 0 and x == 0 else "") + " :: " + st, fill=(255, 255, 0))
            x += im.size[0] + 4
        img_rows.append(r)
H = sum(r.size[1] for r in img_rows)
o = Image.new("RGB", (W, H), (255, 0, 0))
y = 0
for r in img_rows:
    o.paste(r, (0, y))
    y += r.size[1]
o.save(out)
print(out, o.size)
