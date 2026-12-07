#!/usr/bin/env python3
"""Run-5 case table: verdicts.txt (make_verdicts.py) + results.json + run-4 verdicts -> Markdown.

usage (from run-5/): python3 -I make_table.py > table.md   (prints regression list to stderr)
The `vs run 4` column was filled only after verdicts.txt was written.
"""
import json
import sys

res = json.load(open("results.json"))
r4 = {}
for ln in open("../run-4/verdicts.txt"):
    cid, v, saw, d, vs = ln.rstrip("\n").split("|")
    r4[cid] = (v, d)
RANK = {"PASS": 0, "PASS*": 1, "FAIL": 2, "FAIL*": 1}
print("| # | case | verdict | what I saw | defect | vs run 4 | aspect · SSIM(DPR1) · SSIM(ideal) · sharpness "
      "| timings (s) |")
print("|---|---|---|---|---|---|---|---|")
for i, ln in enumerate(open("verdicts.txt"), 1):
    cid, v, saw, d = ln.rstrip("\n").split("|")
    if cid in r4:
        v4, d4 = r4[cid]
        if v4 == v:
            vs = "same" + (f" (run 4: {d4})" if d4 != "-" and d4 != d else "")
        elif d4 in ("R3", "S9", "S10") and RANK[v] < RANK[v4]:
            # not a change in HEXE: run 4 rated this known behaviour PASS*, this run rates it PASS
            vs = f"same behaviour, rated PASS here (run 4 {v4} {d4})"
        elif RANK[v] < RANK[v4] or (v4 == "FAIL*" and v == "PASS"):
            vs = f"**fixed** (run 4 {v4} {d4})"
        else:
            vs = f"**regressed** (run 4 {v4})"
            print("regressed:", cid, v4, "->", v, file=sys.stderr)
    else:
        vs = "new case"
    r = res.get(cid, {})
    g, m, e = r.get("geometry") or {}, r.get("metrics") or {}, r.get("extra") or {}
    met = "-"
    if g and m:
        met = f"{g.get('aspect')} · {m.get('ssim_vs_dpr1')} · {m.get('ssim_vs_ideal')} · {m.get('sharpness_ratio')}"
    t = "-"
    if "scroll_timings" in e:
        t = " ".join(f"{k} {x.get('first_change_s')}/{x.get('settled_s')}" for k, x in e["scroll_timings"].items())
    elif "settle_poll" in e:
        p = e["settle_poll"]
        t = f"stable {p.get('settled_s')}; last change {p.get('first_change_s') or 'before 1 s shot'}"
    vv = {"PASS": "**PASS**", "PASS*": "**PASS\\***", "FAIL": "**FAIL**", "FAIL*": "FAIL\\* (by design)"}[v]
    print(f"| {i} | `{cid}` | {vv} | {saw} | {d} | {vs} | {met} | {t} |")
