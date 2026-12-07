#!/usr/bin/env python3
"""Per-surface reach + action count, first vs last iteration, both modalities.

usage: summary_table.py <first-iter-dir> <last-iter-dir>  → markdown on stdout
Reads the summary tables in <iter>/parts/nav-report-<modality>.<group>.md.
"""
import pathlib
import re
import sys

root = pathlib.Path(__file__).resolve().parent
first, last = sys.argv[1], sys.argv[2]


def ids():
    out = []
    for line in (root / "inventory.md").read_text().splitlines():
        if line.startswith("## Appendix"):
            break
        if line.startswith("| "):
            cell = line.split("|")[1].strip().strip("`")
            if cell and cell != "id" and not re.fullmatch(r":?-+:?", cell):
                out.append(cell)
    return list(dict.fromkeys(out))


def table(it, modality):
    rows = {}
    for part in sorted((root / it / "parts").glob(f"nav-report-{modality}.*.md")):
        for line in part.read_text().splitlines():
            m = re.match(r"^\|\s*`?([a-z][a-z0-9-]+)`?\s*\|([^|]*)\|([^|]*)\|", line)
            if not m or m.group(1) == "id" or m.group(1) in rows:
                continue
            reach = m.group(2).strip().split()[0].strip("*`,.;").lower() if m.group(2).strip() else "?"
            acts = re.match(r"\s*~?(\d+)", m.group(3))
            rows[m.group(1)] = (reach, acts.group(1) if acts else "–")
    return rows


def cell(r):
    return f"{r[0]} ({r[1]})" if r else "—"


inv = ids()
data = {(m, it): table(it, m) for m in ("keyboard", "mouse") for it in (first, last)}
print(f"| surface | keyboard {first} | keyboard {last} | mouse {first} | mouse {last} |")
print("|---|---|---|---|---|")
for i in inv:
    print(f"| {i} | " + " | ".join(cell(data[(m, it)].get(i)) for m in ("keyboard", "mouse") for it in (first, last)) + " |")

print()
print(f"| totals | keyboard {first} | keyboard {last} | mouse {first} | mouse {last} |")
print("|---|---|---|---|---|")
for k in ("yes", "partial", "no", "n/a"):
    vals = []
    for m in ("keyboard", "mouse"):
        for it in (first, last):
            vals.append(str(sum(1 for i in inv if data[(m, it)].get(i, ("",))[0] == k)))
    print(f"| {k} | " + " | ".join(vals) + " |")
other = []
for m in ("keyboard", "mouse"):
    for it in (first, last):
        other.append(str(sum(1 for i in inv if data[(m, it)].get(i, ("",))[0] not in ("yes", "partial", "no", "n/a"))))
print("| other/unparsed | " + " | ".join(other) + " |")
