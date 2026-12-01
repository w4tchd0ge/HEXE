#!/usr/bin/env python3
"""EG2: reopen big project, import a scan IMMEDIATELY (background build running), check pivots at once and later. usage: eg2_early.py"""
import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from eg2lib import *
a = App(MINE, "eg2e", 18950, QA + "/big", fresh=False)
t0 = time.time()
a.start(wait=1.5); a.walkthrough()
a.goto("m"); a.import_scan(QA + "/scan3.xml")
print("imported at +%.1fs" % (time.time() - t0))
def look(label):
    for host in ("127.0.0.2", "127.0.0.5"):
        a.key("/", t=0.4); a.text(host, t=0.4); a.key("Enter", t=1.0); a.key("Home", t=0.5)
        a.snap("%s filter %s" % (label, host), rows=(0, 12))
        a.key(".", t=1.5); a.snap("%s pivot %s" % (label, host), rows=(1, 24)); a.key("Escape", t=0.4)
        a.key("/", t=0.4); a.key("C-u", t=0.3); a.key("Enter", t=0.8)
look("early")
time.sleep(25)
look("late")
t1 = time.time(); a.key("C-q", t=0.3); a.key("Enter", t=0.0)
while a.alive() and time.time() - t1 < 15: time.sleep(0.05)
print("quit %.2fs" % (time.time() - t1))
a.dump(a.d + "/out_early.txt")
