#!/usr/bin/env python3
"""EG4: scope edits under load. usage: eg4_scope.py mine|ref classic|lens [N]"""
import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from eg4lib import *
which, shell = sys.argv[1], sys.argv[2]
N = int(sys.argv[3]) if len(sys.argv) > 3 else 3000
port = {"mine": 18960, "ref": 18961}[which] + (10 if shell == "lens" else 0)
a = App(MINE if which == "mine" else REF, "eg4s%s%s" % (which, shell), port, QA + "/scope-%s-%s" % (which, shell), shell=shell)
a.start(); a.walkthrough()
cls = shell == "classic"


def go(name, sub=None):
    if cls:
        a.click(tabx(a, name) + 1, 1)
        if sub:
            a.click(tabx(a, sub, 1) + 1, 2)
    else:
        if name == "Target":
            pal({"Services": "show services", "Scope": "show scope rules", "Site map": "show site map"}[sub or "Services"])
        else:
            a.goto("t")


def pal(q):
    a.key("C-S-p", t=0.8)
    a.text(q, t=0.8)
    a.key("Enter", t=1.0)


go("Target", "Services")
a.import_scan(XML1)
for t in flood(port, N):
    t.join()
time.sleep(2)
print("rows done; rss", a.rss_cpu())
go("Target", "Scope")
a.snap("scope empty")
t0 = time.time()
rules = [("a", "localhost"), ("e", "127.0.0.4"), ("a", "127.0.0.2"), ("a", "127.0.0.1:18910"), ("e", "localhost:18901/p1")]
th = flood(port, 2000)
for k, r in rules * 3:
    a.key(k, t=0.15)
    a.text(r, t=0.1)
    a.key("Enter", t=0.15)
    a.key("Space", t=0.1)
    a.key("Space", t=0.1)
print("edits took", round(time.time() - t0, 1))
a.key("Home", t=0.2)
for _ in range(4):
    a.key("Delete", t=0.2)
    a.key("y", t=0.2)
a.snap("scope after edits+deletes")
[t.join() for t in th]
print("flood+edits took", round(time.time() - t0, 1))
print("alive", a.alive())
time.sleep(5)
pid, ca, rss = a.rss_cpu()
time.sleep(20)
pid, cb, rss2 = a.rss_cpu()
print("idle 20s ticks", cb - ca, "=> %.2f%%" % ((cb - ca) / 20.0), "rss", rss, rss2)
a.snap("scope final")
go("Target", "Services"); a.key("Home", t=0.6); a.snap("services")
if cls:
    go("Proxy"); a.key("Home", t=0.6); a.snap("proxy history", rows=(0, 25))
    go("Logger"); a.key("Home", t=0.6); a.snap("logger", rows=(0, 25))
    go("Target", "Site map"); a.snap("sitemap", rows=(0, 25))
a.dump()
t1 = time.time()
a.key("C-q", t=0.4)
a.key("Enter", t=0.0)
while a.alive() and time.time() - t1 < 15:
    time.sleep(0.05)
print("quit took", round(time.time() - t1, 2), "alive" if a.alive() else "gone")
