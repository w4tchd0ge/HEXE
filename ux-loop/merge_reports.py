#!/usr/bin/env python3
"""Merge per-group tester reports into one report per modality and check id coverage.

usage: merge_reports.py <iter-dir>   (e.g. ux-loop/iter-01)
"""
import pathlib
import re
import sys

root = pathlib.Path(__file__).resolve().parent
it = pathlib.Path(sys.argv[1]).resolve()

ids = []
for line in (root / "inventory.md").read_text().splitlines():
    if line.startswith("## Appendix"):
        break
    if line.startswith("| "):
        cell = line.split("|")[1].strip().strip("`")
        if cell and cell != "id" and not re.fullmatch(r":?-+:?", cell):
            ids.append(cell)
ids = sorted(set(ids))
print(f"inventory ids: {len(ids)}")

bad = False
for m in ("keyboard", "mouse"):
    out = [f"# Navigation report — {m} only — {it.name}", "",
           "Merged from three testers (groups A/B/C), each a fresh agent on its own "
           "harness session. Parts kept in `parts/`."]
    for g in "ABC":
        part = it / "parts" / f"nav-report-{m}.{g}.md"
        text = part.read_text()
        text = re.sub(r"^(#+) ", lambda x: "#" + x.group(1) + " ", text, flags=re.M)
        out += ["", "---", "", f"## Group {g}", "", text]
    body = "\n".join(out)
    (it / f"nav-report-{m}.md").write_text(body)
    missing = [i for i in ids if not re.search(r"(?<![\w-])" + re.escape(i) + r"(?![\w-])", body)]
    print(f"{m}: {len(body.splitlines())} lines, missing {len(missing)}: {' '.join(missing)}")
    bad |= bool(missing)
sys.exit(1 if bad else 0)
