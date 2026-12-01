#!/usr/bin/env python3
"""EG4: hostile Server/X-Powered-By responses (origin 18911) and non-HTTP bytes (18912). usage: eg4_hostile.py mine|ref classic|lens"""
import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from eg4lib import *
which, shell = sys.argv[1], sys.argv[2]
port = {"mine": 19050, "ref": 19051}[which] + (10 if shell == "lens" else 0)
a = App(MINE if which == "mine" else REF, "eg4h%s%s" % (which, shell), port, QA + "/hostile-%s-%s" % (which, shell), shell=shell)
a.start(); a.walkthrough()
cls = shell == "classic"
for i in range(6):
    r = sh("curl", "-s", "-m", "8", "-i", "-x", "http://127.0.0.1:%d" % port, "http://127.0.0.1:18911/h%d" % i)
    print("hostile", i, r.returncode, len(r.stdout))
for i in range(3):
    r = sh("curl", "-s", "-m", "8", "-i", "-x", "http://127.0.0.1:%d" % port, "http://127.0.0.1:18912/g%d" % i)
    print("garbage", i, r.returncode, len(r.stdout), r.stdout[:30].encode()[:30])
# also a pile of them concurrently with ordinary traffic
for t in flood(port, 400, hosts=["127.0.0.1:18911", "localhost:18901", "127.0.0.1:18912"]):
    t.join()
time.sleep(2)
title = a.tm("display-message", "-p", "-t", "qa", "#{pane_title}").stdout.strip()
print("pane title:", repr(title), "alive", a.alive())
if cls:
    a.click(tabx(a, "Proxy") + 1, 1, t=1)
else:
    a.goto("t")
a.key("Home", t=0.8)
a.snap("history", rows=(0, 30))
a.key("Enter", t=1.2)
a.snap("detail", rows=(0, 40))
a.key("Escape", t=0.5)
# find first hostile row (host :18911) by searching downwards
for _ in range(40):
    a.key("Down", t=0.1)
a.snap("history after down", rows=(0, 30))
if cls:
    a.click(tabx(a, "Target") + 1, 1, t=1)
    a.click(tabx(a, "Graph", 1) + 1, 2, t=1.5)
else:
    a.goto("m")
a.key("Home", t=0.5); a.key("Enter", t=1.0)
a.snap("graph", rows=(0, 30))
pid, ca, rss0 = a.rss_cpu(); time.sleep(10); pid, cb, rss = a.rss_cpu()
print("idle 10s => %.2f%%" % ((cb - ca) / 10.0), "rss", rss0, rss, "alive", a.alive())
a.dump()
t1 = time.time(); a.key("C-q", t=0.4); a.key("Enter", t=0.0)
while a.alive() and time.time() - t1 < 15:
    time.sleep(0.05)
print("quit took", round(time.time() - t1, 2))
print("log:", sh("grep", "-ciE", "panic|error|warn", a.d + "/log").stdout if False else "")
