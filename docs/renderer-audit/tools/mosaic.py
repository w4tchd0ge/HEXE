"""mosaic.py RUN_DIR OUT.png STEP ID... : tile <id>__<STEP>.png 2x2 (960 px wide each), labelled."""
import os, sys
from PIL import Image, ImageDraw

run, out, step, ids = sys.argv[1], sys.argv[2], sys.argv[3], sys.argv[4:]
W = 960
tiles = []
for cid in ids:
    p = os.path.join(run, f"{cid}__{step}.png")
    if not os.path.exists(p):
        continue
    im = Image.open(p).convert("RGB")
    h = int(im.size[1] * W / im.size[0])
    tiles.append((cid, im.resize((W, h), Image.LANCZOS)))
th = max(t[1].size[1] for t in tiles) + 16
cols = 2
rows = (len(tiles) + 1) // 2
o = Image.new("RGB", (cols * (W + 4), rows * th), (255, 0, 0))
d = ImageDraw.Draw(o)
for i, (cid, im) in enumerate(tiles):
    x, y = (i % 2) * (W + 4), (i // 2) * th
    d.rectangle([x, y, x + W, y + 15], fill=(0, 0, 0))
    d.text((x + 3, y + 2), f"{cid} :: {step}", fill=(255, 255, 0))
    o.paste(im, (x, y + 16))
o.save(out)
