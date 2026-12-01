#!/usr/bin/env python3
"""EG2: history delete / clear against the Map, pivots and enrichment line. usage: eg2_hist.py mine|ref [shell]"""
import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from eg2lib import *

which = sys.argv[1]; shell = sys.argv[2] if len(sys.argv) > 2 else "lens"
a = App(MINE if which == "mine" else REF, "eg2h" + which, 18930 if which == "mine" else 18931, QA + "/runh-" + which, shell=shell)
a.start(); a.walkthrough()
a.goto("m"); a.import_scan(XML1)
for i in range(30):
    proxy_get(a.port, "http://localhost:18901/p%d?id=%d&k=v" % (i % 5, i), "Cookie: sid=s%d" % i)
    proxy_get(a.port, "http://127.0.0.2:18902/q%d?u=%d" % (i % 3, i))
time.sleep(1.5)
a.goto("m"); a.key("Home", t=0.8); a.snap("map 60 reqs", rows=(0, 22))
a.key(".", t=1.0); a.snap("pivot localhost", rows=(6, 22)); a.key("Escape")
a.goto("t"); a.key("Home", "Down"); time.sleep(1); a.snap("traffic row2 (derived line)", rows=(0, 14))
a.key(".", t=1.0); a.snap("traffic pivot", rows=(0, 22)); a.key("Escape")
# delete the selected row
a.key("Delete"); a.snap("delete prompt", rows=(8, 30)); a.key("y", t=1.2)
a.snap("traffic after delete 1", rows=(0, 8))
# mark and delete many: Space marks (mark rows mode via F8 m)
a.key("F8", t=0.5); a.snap("mode menu", rows=(0, 25)); a.key("m", t=0.5)
for _ in range(10):
    a.key("Space", t=0.15)
a.snap("marked", rows=(0, 18)); a.key("Delete", t=0.8); a.snap("delete many prompt", rows=(8, 30)); a.key("y", t=1.5)
a.key("Escape")
time.sleep(float(os.environ.get("WAIT","0")))
a.snap("traffic after delete many", rows=(0, 8))
a.goto("m"); a.key("Home", t=1.0); a.snap("map after deletes", rows=(0, 22))
a.key(".", t=1.0); a.snap("pivot localhost after deletes", rows=(6, 22)); a.key("Escape")
a.key("Down", t=1.0); a.snap("map .2 after deletes", rows=(0, 22))
a.key("Up", t=1.5); a.snap("map localhost reselected", rows=(0, 22))
# palette: look for clear
a.key("C-p", t=0.6); a.text("clear", t=0.8); a.snap("palette clear", rows=(0, 30))
a.key("Escape")
a.key("C-q"); a.key("Enter", t=1.5)
a.dump(); print(a.d + "/out.txt")
