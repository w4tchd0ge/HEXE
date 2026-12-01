#!/usr/bin/env python3
"""Print a harness out.txt compactly: trailing blanks stripped, empty-ish lines dropped.
usage: eg5_view.py out.txt [label-substring] [maxcols]"""
import sys
p = sys.argv[1]
want = sys.argv[2] if len(sys.argv) > 2 else ""
cols = int(sys.argv[3]) if len(sys.argv) > 3 else 400
show = True
for line in open(p, encoding="utf-8", errors="replace"):
    line = line.rstrip()
    if line.startswith("=== "):
        show = want in line
        if show:
            print(line)
        continue
    if not show:
        continue
    t = line.replace("│", " ").strip()
    if not t:
        continue
    print(line[:cols].rstrip())
