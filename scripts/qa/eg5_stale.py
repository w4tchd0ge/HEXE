#!/usr/bin/env python3
"""EG5 P6: host card right after import + a burst of traffic: does the service row get its
request count without another change? usage: eg5_stale.py mine|ref [runs]"""
import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from eg5_seed import *  # noqa

which = sys.argv[1]
runs = int(sys.argv[2]) if len(sys.argv) > 2 else 3
for n in range(runs):
    a = App(MINE if which == "mine" else REF, "eg5s" + which, 19504, QA + "/stale-" + which, shell="lens")
    a.start(); a.walkthrough()
    a.goto("m"); a.import_scan(SCAN_A)
    seed(a.port)
    time.sleep(4)
    s = a.screen()
    row = [l for l in s.splitlines() if "18901 http  nginx" in l]
    card = [l[80:].rstrip() for l in row]
    print("run %d: %s" % (n, card), [l[:20] for l in s.splitlines() if "Traffic" in l][:1], [l[80:] for l in s.splitlines() if "requests in Traffic" in l])
    a.key("Escape"); a.key("Down"); a.key("Up", t=2)
    row = [l[80:].rstrip() for l in a.screen().splitlines() if "18901 http  nginx" in l]
    print("   reselect: %s" % row)
    a.key("C-q"); a.key("Enter", t=1.5); a.kill()
