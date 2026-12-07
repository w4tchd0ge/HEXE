#!/usr/bin/env python3
"""Run-2 case table: verdicts.txt (judged by eye) + results.json (metrics) -> Markdown.

usage (from run-2/): python3 -I make_table.py > table.md
verdicts.txt lines: id|verdict|what I saw|defect ids|vs run-1
"""
import json

res = json.load(open("results.json"))
rows = []
for ln in open("verdicts.txt"):
    ln = ln.rstrip("\n")
    if not ln or ln.startswith("#"):
        continue
    parts = ln.split("|")
    cid, verdict, saw, defect = parts[:4]
    vs = parts[4] if len(parts) > 4 else ""
    r = res.get(cid, {})
    g = r.get("geometry") or {}
    m = r.get("metrics") or {}
    met = "-"
    if g and m:
        met = (f"{g.get('aspect', '-')} · {m.get('ssim_vs_dpr1', '-')} · {m.get('ssim_vs_ideal', '-')}"
               f" · {m.get('sharpness_ratio', '-')}")
    rows.append((cid, verdict, saw, defect, vs, met))

print("| # | case | verdict | what I saw | defect | vs run-1 | aspect · SSIM(DPR1) · SSIM(ideal) · sharpness |")
print("|---|---|---|---|---|---|---|")
for i, (cid, v, saw, d, vs, met) in enumerate(rows, 1):
    vv = {"PASS": "**PASS**", "PASS*": "**PASS\\***", "FAIL": "**FAIL**", "FAIL*": "FAIL\\* (by design)"}.get(v, v)
    print(f"| {i} | `{cid}` | {vv} | {saw} | {d} | {vs} | {met} |")
