#!/usr/bin/env python3
"""Run-4 case table: verdicts.txt (from make_verdicts.py) + results.json -> Markdown.

usage (from run-4/): python3 -I make_table.py > table.md
"""
import json

res = json.load(open("results.json"))
print("| # | case | verdict | what I saw | defect | vs run 3 | aspect · SSIM(DPR1) · SSIM(ideal) · sharpness "
      "| timings (s) |")
print("|---|---|---|---|---|---|---|---|")
for i, ln in enumerate(open("verdicts.txt"), 1):
    cid, v, saw, d, vs = ln.rstrip("\n").split("|")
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
