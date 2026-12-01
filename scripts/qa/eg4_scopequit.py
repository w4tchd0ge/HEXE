#!/usr/bin/env python3
"""EG4: scope edit then immediate quit: is the rule persisted? usage: eg4_scopequit.py mine|ref [delay]"""
import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from eg4lib import *
which = sys.argv[1]
delay = float(sys.argv[2]) if len(sys.argv) > 2 else 0.0
d = QA + "/sq-" + which
a = App(MINE if which == "mine" else REF, "eg4q" + which, 19120, d, shell="classic")
a.start(); a.walkthrough()
a.click(tabx(a, "Target") + 1, 1, t=0.8); a.click(tabx(a, "Scope", 1) + 1, 2, t=0.8)
for i in range(3):
    a.key("a", t=0.4); a.text("host%d.example" % i, t=0.2); a.key("Enter", t=0.0)
    time.sleep(delay)
t1 = time.time()
a.key("C-q", t=0.2); a.key("Enter", t=0.0)
while a.alive() and time.time() - t1 < 10:
    time.sleep(0.05)
print("quit", round(time.time() - t1, 2))
print(open(d + "/proj/scope.toml").read() if os.path.exists(d + "/proj/scope.toml") else "NO scope.toml")
