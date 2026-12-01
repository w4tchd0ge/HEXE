#!/usr/bin/env python3
"""EG4: lens-shell sanity (pivots, Map card, Findings, scope view). usage: eg4_lens.py mine|ref"""
import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from eg4lib import *
which = sys.argv[1]
port = 19400 if which == "mine" else 19401
a = App(MINE if which == "mine" else REF, "eg4n" + which, port, QA + "/lens-" + which, shell="lens")
a.start(); a.walkthrough()
a.goto("m"); a.import_scan(XML1)
for i in range(4):
    proxy_get(port, "http://localhost:18901/s%d?a=%d" % (i, i), "Cookie: sid=abc%d" % i)
proxy_get(port, "http://127.0.0.2:18902/z?q=1")
proxy_get(port, "http://127.0.0.1:18911/hostile")
time.sleep(1.5)
a.goto("t"); a.key("Home", t=0.6); a.snap("traffic", rows=(0, 30)); a.key(".", t=1.3); a.snap("traffic pivot", rows=(0, 40)); a.key("Escape", t=0.4)
a.key("Enter", t=1.0); a.snap("traffic opened", rows=(0, 30)); a.key("Escape", t=0.4)
a.goto("m"); a.key("Home", t=0.8); a.snap("map", rows=(0, 30)); a.key(".", t=1.3); a.snap("map pivot", rows=(0, 40)); a.key("Escape", t=0.4)
a.key("Enter", t=1.0); a.snap("map enter", rows=(0, 30)); a.key("Down", t=0.4); a.key("Enter", t=1.0); a.snap("map enter2", rows=(0, 30))
a.key("Escape", t=0.6); a.snap("map back", rows=(0, 30))
a.goto("f"); a.snap("findings lens", rows=(0, 20))
a.goto("s"); a.snap("signals lens", rows=(0, 20))
a.goto("j"); a.snap("jobs lens", rows=(0, 20))
a.key("C-S-p", t=0.8); a.text("show scope rules", t=0.8); a.key("Enter", t=1.0)
a.key("a", t=0.4); a.text("localhost", t=0.2); a.key("Enter", t=0.8); a.snap("scope", rows=(0, 20))
a.dump()
a.key("C-q"); a.key("Enter", t=1.5)
