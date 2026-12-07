#!/usr/bin/env python3
"""make_compare.py: run-6 verdicts.txt vs run-5 verdicts.txt (same ids) -> compare.txt
(id | run-5 verdict | run-6 verdict | fixed / same / regressed / new). PASS‡ (a flaw in the debug
build only) ranks with PASS* as run 5 graded debug-only flaws PASS*."""
import os

D = os.path.dirname(os.path.abspath(__file__))
RANK = {"PASS": 3, "PASS‡": 2, "PASS*": 2, "FAIL*": 1, "FAIL": 0}


def load(p, sep):
    out = {}
    for ln in open(p, encoding="utf-8"):
        f = [x.strip() for x in ln.rstrip("\n").split(sep)]
        if len(f) >= 2 and f[0]:
            out[f[0]] = f[1:]
    return out


r5 = load(os.path.join(D, "..", "run-5", "verdicts.txt"), "|")
r6 = load(os.path.join(D, "verdicts.txt"), " | ")
rows = []
for cid, v in r6.items():
    if cid not in r5:
        rows.append((cid, "-", v[0], "new"))
        continue
    a, b = RANK[r5[cid][0]], RANK[v[0]]
    tag = "fixed" if b > a else "regressed" if b < a else "same"
    rows.append((cid, r5[cid][0], v[0], tag))
with open(os.path.join(D, "compare.txt"), "w", encoding="utf-8") as fh:
    for r in rows:
        fh.write(" | ".join(r) + "\n")
from collections import Counter  # noqa: E402
print(Counter(r[3] for r in rows))
for r in rows:
    if r[3] in ("regressed", "fixed"):
        print(r)
