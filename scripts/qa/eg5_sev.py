#!/usr/bin/env python3
"""EG5: host card's Services row after a finding's severity edit (lens). usage: eg5_sev.py mine|ref"""
import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from eg5_seed import *  # noqa

which = sys.argv[1]
a = App(MINE if which == "mine" else REF, "eg5v" + which, 19505, QA + "/sev-" + which, shell="lens")
a.start(); a.walkthrough()
a.goto("m"); a.import_scan(SCAN_A)
seed(a.port)
time.sleep(2)
a.goto("t"); a.key("Home"); a.key("M-f", t=1.0)
a.goto("m"); a.key("Home", t=1.5)
print("after create:", [l[80:].rstrip() for l in a.screen().splitlines() if "18901 http  nginx" in l or "F-1" in l])
a.goto("f")
p = find(a, "High  Critical")
a.click(p[0], p[1], t=1.0)
a.goto("m"); a.key("Home", t=1.5); time.sleep(3); a.key("Down"); a.key("Up", t=2)
print("after edit:", [l[64:].rstrip() for l in a.screen().splitlines() if "18901 http  nginx" in l or "F-1" in l])
a.goto("f"); a.key("Escape"); a.click(30, 5); a.key("Delete"); a.key("y", t=1.0)
a.goto("m"); a.key("Home", t=1.5); time.sleep(3); a.key("Down"); a.key("Up", t=2)
print("after delete:", [l[64:].rstrip() for l in a.screen().splitlines() if "18901 http  nginx" in l or "F-1" in l or "Findings" in l])
a.key("C-q"); a.key("Enter", t=1.5); a.kill()
