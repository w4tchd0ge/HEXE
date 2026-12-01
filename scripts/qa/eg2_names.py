#!/usr/bin/env python3
"""EG2: traffic by NAME and by ADDRESS to a scanned host. usage: eg2_names.py mine|ref [shell]"""
import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from eg2lib import *
which = sys.argv[1]; shell = sys.argv[2] if len(sys.argv) > 2 else "lens"
a = App(MINE if which == "mine" else REF, "eg2n" + which, 18980 if which == "mine" else 18981, QA + "/runn-" + which, shell=shell)
a.start(); a.walkthrough()
a.goto("m"); a.import_scan(XML1)
for i in range(3): proxy_get(a.port, "http://localhost:18901/n%d?a=%d" % (i, i))
for i in range(2): proxy_get(a.port, "http://127.0.0.1:18901/addr%d?b=%d" % (i, i))
time.sleep(1.2)
a.key("Home", t=0.8); a.snap("map after name+addr", rows=(0, 18))
a.key(".", t=1.2); a.snap("map pivot", rows=(6, 24)); a.key("Escape")
a.goto("t"); a.key("Home", t=0.5); a.snap("traffic list", rows=(0, 10))
for i in range(5):
    a.key("Home", t=0.3)
    for _ in range(i): a.key("Down", t=0.2)
    time.sleep(0.8); a.key(".", t=1.2); a.snap("traffic row %d pivot" % i, rows=(0, 12)); a.key("Escape", t=0.3)
a.key("C-q"); a.key("Enter", t=1.5)
a.dump(); print(a.d + "/out.txt")
