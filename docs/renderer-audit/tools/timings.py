#!/usr/bin/env python3
"""timings.py RUN_DIR : debug vs release (`__rel`) timings per case from results.json.

Prints one line per timed case: settle after a resize (settle_poll), scroll / pan steps
(first change and settled, seconds after the input), and the render wait. Run 6."""
import json
import os
import sys


def steps(ex):
    out = {}
    for key in ("scroll_timings", "pan_timings"):
        for k, v in (ex.get(key) or {}).items():
            out[k] = (v.get("first_change_s"), v.get("settled_s"))
    sp = ex.get("settle_poll")
    if sp:
        out["settle"] = (sp.get("first_change_s"), sp.get("settled_s"))
    return out


def main():
    run = sys.argv[1]
    res = json.load(open(os.path.join(run, "results.json")))
    for cid in sorted(res):
        if cid.endswith("__rel"):
            continue
        rel = res.get(cid + "__rel")
        if not rel:
            continue
        a, b = steps(res[cid].get("extra") or {}), steps(rel.get("extra") or {})
        if not a and not b:
            continue
        parts = []
        for k in a:
            if k in b:
                parts.append(f"{k} {a[k][0]}/{a[k][1]} -> {b[k][0]}/{b[k][1]}")
        print(cid, " | ".join(parts))


if __name__ == "__main__":
    main()
