#!/usr/bin/env python3
"""EG2: Logger/Proxy 'Clear' then Map/pivots. usage: eg2_clear.py mine|ref"""
import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from eg2lib import *
which = sys.argv[1]
a = App(MINE if which == "mine" else REF, "eg2x" + which, 18990 if which == "mine" else 18991, QA + "/runx-" + which, shell="lens")
a.start(); a.walkthrough()
a.goto("m"); a.import_scan(XML1)
for i in range(20): proxy_get(a.port, "http://localhost:18901/c%d?a=%d" % (i % 4, i))
time.sleep(1)
a.goto("t"); a.key("C-p", t=0.6); a.text("clear", t=0.9); a.snap("palette clear", rows=(0, 24))
a.key("Down", t=0.3); 
a.key("Escape")
for q in ("Clear the log", "Clear history"):
    a.key("C-p", t=0.6); a.text(q, t=0.9); a.snap("palette " + q, rows=(0, 14)); a.key("Enter", t=1.0); a.snap("after " + q, rows=(0, 30))
    a.key("y", t=1.2); a.snap("after confirm " + q, rows=(0, 12))
a.goto("m"); a.key("Home", t=1.2); a.snap("map after clear", rows=(0, 16)); a.key(".", t=1.2); a.snap("pivot after clear", rows=(6, 22)); a.key("Escape")
a.goto("t"); a.snap("traffic after clear", rows=(0, 14))
a.key("C-q"); a.key("Enter", t=1.5)
a.dump(); print(a.d + "/out.txt")
