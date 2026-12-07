#!/usr/bin/env python3
"""Shrink a run directory under its size budget without losing resolution (run 4).

usage: shrink_run.py RUN_DIR [--all]

Run 6: pan steps `p<i>-<name>[-first]` and `panned` are steps too; `--all` also converts every
truth image (dpr1/dpr2/full), the `__rel` panes and every `__terminal.png` (debug `__pane.png`
stays untouched).

Step shots (before, during, t0.1s/t0.3s/t1s, back-0.3s, away, overlay, closed-0.3s,
scrolled, end, s<i>-<step>[-first]) are re-saved as 256-colour palette PNGs at full
resolution (no dithering). For the release-binary copies (`__rel`), whose ground truth is
the same page at the same viewport as the debug case, the truth images and the final
window are converted the same way. `__pane.png` and the debug cases' `__terminal.png`
and truth images are kept untouched (the key evidence). Files already in palette mode
are skipped, so the script can run again.
"""
import os
import sys

from PIL import Image

STEPS = ("before", "during", "t0.1s", "t0.3s", "t1s", "back-0.3s", "away", "overlay",
         "closed-0.3s", "scrolled", "end",
         # run 5 steps
         "back-0.1s", "back-1s", "zoom-t1s", "zoom-t3s", "zoomed", "out-0.4s", "out-t1s", "t3s",
         "overlay-3s", "closed-1s", "right", "down-0s", "down-0.6s", "up-0.1s", "up-0.5s",
         # run 6
         "panned")
ALL = "--all" in __import__("sys").argv  # run 6: also every truth image, `__rel` panes, terminals


def kind(name):
    stem = name[:-4]
    step = stem.rsplit("__", 1)[-1]
    if step in STEPS or (step[:1] in "sp" and step[1:2].isdigit() and "-" in step):
        return "step"
    if ALL and ("truth-" in step or stem.endswith("__rel__pane") or step == "terminal"):
        return "all"
    if stem.endswith("__rel__terminal") or "__rel__truth-dpr" in stem:
        return "rel"
    return None


def main():
    run = sys.argv[1]
    before = after = 0
    for f in sorted(os.listdir(run)):
        if not f.endswith(".png") or not kind(f):
            continue
        p = os.path.join(run, f)
        im = Image.open(p)
        if im.mode == "P":
            continue
        before += os.path.getsize(p)
        q = im.convert("RGB").quantize(256, method=Image.Quantize.FASTOCTREE, dither=Image.Dither.NONE)
        q.save(p, optimize=True)
        after += os.path.getsize(p)
    print(f"re-saved: {before / 1e6:.1f} MB -> {after / 1e6:.1f} MB")


if __name__ == "__main__":
    main()
