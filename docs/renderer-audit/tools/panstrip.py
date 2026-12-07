#!/usr/bin/env python3
"""panstrip.py RUN_DIR OUT.png CID [TILE_W]: the pane of every pan step (p<i>-<name>.png, settled
frames; the `-first` frames with FIRST=1) side by side, 5 per row, for viewing. Run 6."""
import glob
import os
import re
import sys

from PIL import Image, ImageDraw

run, out, cid = sys.argv[1:4]
tw = int(sys.argv[4]) if len(sys.argv) > 4 else 440
notes = open(os.path.join(run, f"{cid}__notes.txt")).read()
m = re.search(r'"pan_box": \[(\d+), (\d+), (\d+), (\d+)\]', notes)
first = bool(os.environ.get("FIRST"))
files = glob.glob(os.path.join(run, f"{cid}__p[0-9]-*.png"))
files = [f for f in files if f.endswith("-first.png") == first]
files.sort(key=lambda p: int(re.search(r"__p(\d)-", p).group(1)))
tiles = []
for f in files:
    im = Image.open(f).convert("RGB")
    if m:
        l, t, r, b = map(int, m.groups())
        k = 0.5 if "__4k__" in cid else 1  # step shots of 4K runs are saved at 50 %
        im = im.crop((int(l * k), max(0, int(t * k) - 30), int(r * k) + 1,
                      min(im.size[1], int(b * k) + 40)))
    h = int(im.size[1] * tw / im.size[0])
    tiles.append((re.search(r"__(p\d-[^/]*)\.png", f).group(1), im.resize((tw, h), Image.LANCZOS)))
if not tiles:
    sys.exit("no step shots")
th = max(t[1].size[1] for t in tiles) + 14
rows = (len(tiles) + 4) // 5
o = Image.new("RGB", (5 * (tw + 4), rows * th), (60, 0, 0))
d = ImageDraw.Draw(o)
for i, (name, im) in enumerate(tiles):
    x, y = (i % 5) * (tw + 4), (i // 5) * th
    o.paste(im, (x, y + 14))
    d.text((x + 2, y + 1), name, fill=(255, 255, 0))
o.save(out)
