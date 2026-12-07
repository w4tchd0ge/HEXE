#!/usr/bin/env python3
"""make_table.py: §3 of report.md from verdicts.txt + compare.txt + results.json -> table.md.
Columns: # | case | verdict | what I saw | defect / note | vs run 5 | aspect · SSIM(DPR1) · sharpness |
evidence. Evidence files are `<case>__terminal.png`, `__pane.png`, `__truth-dpr1/2.png`,
`__notes.txt` plus the step shots named in the last column."""
import glob
import json
import os

D = os.path.dirname(os.path.abspath(__file__))
res = json.load(open(os.path.join(D, "results.json")))
cmp_ = {}
for ln in open(os.path.join(D, "compare.txt"), encoding="utf-8"):
    f = ln.rstrip("\n").split(" | ")
    cmp_[f[0]] = f"{f[3]} ({f[1]})" if f[3] != "new" else "new"
rows = ["| # | case | verdict | what I saw | defect / note | vs run 5 | aspect · SSIM(DPR1) · sharp | step shots |",
        "|---|---|---|---|---|---|---|---|"]
for i, ln in enumerate(open(os.path.join(D, "verdicts.txt"), encoding="utf-8"), 1):
    cid, v, saw, defect = ln.rstrip("\n").split(" | ", 3)
    r = res.get(cid, {})
    g, m = r.get("geometry") or {}, r.get("metrics") or {}
    met = " · ".join(str(x) for x in (g.get("aspect", "-"), m.get("ssim_vs_dpr1", "-"),
                                       m.get("sharpness_ratio", "-")))
    steps = sorted({os.path.basename(p)[len(cid) + 2:-4] for p in glob.glob(os.path.join(D, f"{cid}__*.png"))}
                   - {"terminal", "pane", "truth-dpr1", "truth-dpr2"})
    steps = [s for s in steps if not s.startswith("rel__")]
    vb = f"**{v}**"
    rows.append(f"| {i} | `{cid}` | {vb} | {saw.replace('|', '/')} | {defect.replace('|', '/')} | "
                f"{cmp_.get(cid, '-')} | {met} | {len(steps)}: {', '.join(steps[:6])}{' …' if len(steps) > 6 else ''} |")
with open(os.path.join(D, "table.md"), "w", encoding="utf-8") as fh:
    fh.write("\n".join(rows) + "\n")
print(len(rows) - 2, "rows")
