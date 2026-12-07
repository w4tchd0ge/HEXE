#!/usr/bin/env python3
"""timedstrip.py RUN_DIR OUT.png STEPS CID... : for each case one row of the right half (top 45 %)
of the given step shots (comma list, e.g. t0.1s,t0.3s,t1s), side by side. Viewing / evidence
helper for timed resize cases. Run 6."""
import os
import sys

from PIL import Image, ImageDraw

run, out, steps, ids = sys.argv[1], sys.argv[2], sys.argv[3].split(","), sys.argv[4:]
rows = []
for cid in ids:
    tiles = []
    for st in steps:
        p = os.path.join(run, f"{cid}__{st}.png")
        if not os.path.exists(p):
            continue
        im = Image.open(p).convert("RGB")
        w, h = im.size
        tiles.append((st, im.crop((int(w * 0.5), 0, w, int(h * 0.45)))))
    if not tiles:
        continue
    th = max(t.size[1] for _, t in tiles) + 16
    r = Image.new("RGB", (sum(t.size[0] + 8 for _, t in tiles), th), (60, 0, 0))
    d = ImageDraw.Draw(r)
    x = 0
    for st, t in tiles:
        r.paste(t, (x, 16))
        d.text((x + 2, 2), f"{cid} :: {st}", fill=(255, 255, 0))
        x += t.size[0] + 8
    rows.append(r)
W = max(r.size[0] for r in rows)
o = Image.new("RGB", (W, sum(r.size[1] for r in rows)), (60, 0, 0))
y = 0
for r in rows:
    o.paste(r, (0, y))
    y += r.size[1]
o.save(out)
print(out, o.size)
