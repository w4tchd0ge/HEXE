#!/usr/bin/env python3
"""EG4: careful scope edits (one dialog at a time) under proxy load, then in-scope filter + Services run rows.
usage: eg4_scope2.py mine|ref classic|lens"""
import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from eg4lib import *
which, shell = sys.argv[1], sys.argv[2]
port = {"mine": 18980, "ref": 18981}[which] + (10 if shell == "lens" else 0)
a = App(MINE if which == "mine" else REF, "eg4t%s%s" % (which, shell), port, QA + "/scope2-%s-%s" % (which, shell), shell=shell)
a.start(); a.walkthrough()
cls = shell == "classic"


def pal(q):
    a.key("C-S-p", t=0.8); a.text(q, t=0.8); a.key("Enter", t=1.0)


def go(name, sub=None):
    if cls:
        a.click(tabx(a, name) + 1, 1)
        if sub:
            a.click(tabx(a, sub, 1) + 1, 2)
    elif name == "Target":
        pal({"Services": "show services", "Scope": "show scope rules"}[sub])
    else:
        a.goto("t")


def rule(kind, host):
    a.key(kind, t=0.5)
    a.text(host, t=0.3)
    a.key("Enter", t=0.5)
    if "Add " in a.screen() and "rule" in a.screen().split("Add ")[1][:12]:
        a.key("Escape", t=0.3)   # dialog still open: leave it, count as noise


go("Target", "Services"); a.import_scan(XML1)
for t in flood(port, 3000): t.join()
time.sleep(2)
go("Target", "Scope")
th = flood(port, 3000)
t0 = time.time()
for i in range(12):
    rule("a" if i % 3 else "e", ["localhost", "127.0.0.2", "127.0.0.4", "127.0.0.1"][i % 4] + (":189%02d" % i if i > 7 else ""))
    a.key("Space", t=0.1)
print("edits took", round(time.time() - t0, 1))
a.snap("rules")
[t.join() for t in th]
time.sleep(2)
for i in range(3):
    a.key("Delete", t=0.3); a.key("y", t=0.4)
a.snap("rules after deletes")
# in-scope filter
if cls:
    go("Proxy"); a.key("Home", t=0.5)
    s = a.screen()
    a.snap("proxy unfiltered", rows=(0, 22))
else:
    go("Proxy"); a.snap("traffic unfiltered", rows=(0, 22))
# click the scope chip
for y, line in enumerate(a.screen().splitlines()[:6]):
    x = line.find(" scope")
    if x >= 0 and "filter" in line or (x >= 0 and y >= 2 and "Dashboard" not in line):
        a.click(x + 2, y + 1, t=1.2); break
a.snap("after scope chip click", rows=(0, 22))
# services run rows
go("Target", "Services"); a.key("Home", t=0.6)
a.snap("services", rows=(0, 30))
a.key("Enter", t=0.6); a.key("Down", t=0.4); a.key("r", t=0.9)
a.snap("services run key", rows=(0, 40))
a.key("Escape", t=0.4); a.key(".", t=1.2); a.snap("services pivot", rows=(0, 40)); a.key("Escape", t=0.4)
pid, ca, _ = a.rss_cpu(); time.sleep(20); pid, cb, rss = a.rss_cpu()
print("idle 20s => %.2f%%" % ((cb - ca) / 20.0), "rss", rss)
a.dump()
t1 = time.time(); a.key("C-q", t=0.4); a.key("Enter", t=0.0)
while a.alive() and time.time() - t1 < 15:
    time.sleep(0.05)
print("quit took", round(time.time() - t1, 2))
