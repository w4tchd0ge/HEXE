#!/usr/bin/env python3
"""EG4: reopen the scope2 lens project (rules persisted) and exercise the Traffic `scope` chip + count. usage: eg4_reopen.py mine|ref"""
import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from eg4lib import *
which = sys.argv[1]
d = QA + "/scope2-%s-lens" % which
a = App(MINE if which == "mine" else REF, "eg4r" + which, 19001, d, shell="lens", fresh=False)
t0 = time.time()
a.start(wait=4)
a.walkthrough()
a.goto("t")
print(a.screen().splitlines()[0][:120])
a.snap("traffic reopened", rows=(0, 8))
line = a.screen().splitlines()[0]
x = line.find(" scope")
print("scope chip x", x)
a.click(x + 2, 1, t=1.5)
a.snap("scope chip on", rows=(0, 10))
print(a.screen().splitlines()[0][:130])
a.click(x + 2, 1, t=1.5)
print(a.screen().splitlines()[0][:130])
a.dump()
a.key("C-q"); a.key("Enter", t=1.5)
