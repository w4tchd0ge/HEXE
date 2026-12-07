#!/usr/bin/env python3
"""dedupe_run.py RUN_DIR : drop files that duplicate other evidence (run 6, to stay under 200 MB).

- `<id>__p<i>-<step>-first.png` when it is pixel-identical to `<id>__p<i>-<step>.png` (the step
  had one frame); the same for `__s<i>-…-first.png`.
- `<id>__rel__truth-dpr1/2.png` when the release case's truth viewport (notes) equals the debug
  case's: the truth is then the same Chromium render of the same page; use the debug case's file.
Prints what it removed and writes RUN_DIR/deduped.txt."""
import os
import re
import sys

from PIL import Image, ImageChops


def viewport(notes):
    try:
        m = re.search(r"truth viewport \(CSS px, from the marker\): (\[[^\]]*\]|None)", open(notes).read())
        return m.group(1) if m else None
    except OSError:
        return None


def main():
    run = sys.argv[1]
    removed = []
    files = set(os.listdir(run))
    for f in sorted(files):
        m = re.match(r"(.+__[ps]\d-.+)-first\.png$", f)
        if m and m.group(1) + ".png" in files:
            a = Image.open(os.path.join(run, f)).convert("RGB")
            b = Image.open(os.path.join(run, m.group(1) + ".png")).convert("RGB")
            if a.size == b.size and ImageChops.difference(a, b).getbbox() is None:
                removed.append(f)
        m = re.match(r"(.+)__rel__truth-dpr[12]\.png$", f)
        if m:
            base = m.group(1)
            v1 = viewport(os.path.join(run, f"{base}__notes.txt"))
            v2 = viewport(os.path.join(run, f"{base}__rel__notes.txt"))
            same_file = f.replace("__rel__", "__")
            if v1 and v1 == v2 and same_file in files:
                removed.append(f)
    for f in removed:
        os.remove(os.path.join(run, f))
    with open(os.path.join(run, "deduped.txt"), "w") as fh:
        fh.write("Removed as duplicates (see tools/dedupe_run.py): `-first` frames identical to the "
                 "settled frame; `__rel` truth images whose viewport equals the debug case's (use the "
                 "debug case's truth).\n" + "\n".join(removed) + "\n")
    print(len(removed), "removed")


if __name__ == "__main__":
    main()
