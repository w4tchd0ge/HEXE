#!/usr/bin/env python3
"""Ground truth for cases whose pane has no measurable marker.

usage: truth_only.py RUN_DIR MATRIX.json ID=WxH [ID=WxH ...]
W x H = CSS viewport (read from the pane footer, or HEXE's 1024 default when
no Chromium picture was drawn). Writes <id>__truth-dpr1/2.png.
"""
import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import analyze as A  # noqa: E402
import ralib as R  # noqa: E402


def main():
    run_dir, matrix = sys.argv[1], sys.argv[2]
    cases = {c["id"]: c for c in json.load(open(matrix))}
    scratch = os.path.join(R.REPO, ".ra-scratch", "truth-only")
    os.makedirs(scratch, exist_ok=True)
    srv, port = R.start_server(os.path.join(scratch, "pages-served"))
    try:
        for arg in sys.argv[3:]:
            cid, wh = arg.split("=")
            w, h = (int(x) for x in wh.split("x"))
            url = f"http://127.0.0.1:{port}/{cases[cid]['content']}.html"
            for dpr in (1, 2):
                A.truth(url, w, h, os.path.join(run_dir, f"{cid}__truth-dpr{dpr}.png"), dpr, scratch)
            with open(os.path.join(run_dir, f"{cid}__notes.txt"), "a") as fh:
                fh.write(f"\n--- truth rendered separately at {w}x{h} CSS px (no measurable marker) ---\n")
            print(cid, w, h)
    finally:
        R.stop(srv)
        R.stop_all()


if __name__ == "__main__":
    main()
