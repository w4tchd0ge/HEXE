#!/usr/bin/env python3
"""EG4 load: N requests/8 threads with Graph navigation, pivot menus and scope edits meanwhile; RSS, latency, idle, quit.
usage: eg4_load.py mine|ref N [classic|lens]"""
import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from eg4lib import *
which = sys.argv[1]; N = int(sys.argv[2]); shell = sys.argv[3] if len(sys.argv) > 3 else "lens"
port = (19300 if which == "mine" else 19301) + (10 if shell == "lens" else 0)
a = App(MINE if which == "mine" else REF, "eg4w%s%s" % (which, shell), port, QA + "/load-%s-%s" % (which, shell), shell=shell)
a.start(); a.walkthrough()
cls = shell == "classic"


def pal(q):
    a.key("C-S-p", t=0.8); a.text(q, t=0.8); a.key("Enter", t=1.0)


if cls:
    a.click(tabx(a, "Target") + 1, 1, t=0.8); a.click(tabx(a, "Services", 1) + 1, 2, t=0.8)
else:
    a.goto("m")
a.import_scan(XML1)
pid, c0, rss0 = a.rss_cpu()
print("start rss KiB", rss0)
t0 = time.time()
ths = flood(port, N, hosts=["localhost:18901", "127.0.0.2:18902", "127.0.0.4:18901", "127.0.0.1:18910", "127.0.0.1:18911"])
i = 0
lat = []
hosts = ["localhost", "127.0.0.2", "127.0.0.4"]
while any(t.is_alive() for t in ths):
    if cls:
        a.click(tabx(a, "Target") + 1, 1, t=0.3)
        a.click(tabx(a, "Graph", 1) + 1, 2, t=0.3)
    else:
        a.goto("m" if i % 2 == 0 else "t")
    t1 = time.time(); a.key("Down", t=0.0)
    for _ in range(60):
        if a.screen():
            break
    lat.append(time.time() - t1)
    a.key("Enter", t=0.4); a.key(".", t=0.7); a.key("Escape", t=0.2); a.key("Escape", t=0.2)
    # scope edit while loading
    if cls:
        a.click(tabx(a, "Target") + 1, 1, t=0.2); a.click(tabx(a, "Scope", 1) + 1, 2, t=0.3)
    else:
        pal("show scope rules")
    a.key("a" if i % 2 else "e", t=0.3); a.text(hosts[i % 3], t=0.2); a.key("Enter", t=0.3)
    a.key("Escape", t=0.2)
    if i % 3 == 2:
        a.key("Delete", t=0.2); a.key("y", t=0.2)
    i += 1
[t.join() for t in ths]
print("load of", N, "took", round(time.time() - t0, 1), "s; nav loops", i, "keystroke->screen max/avg ms", int(1000 * max(lat)), int(1000 * sum(lat) / len(lat)))
time.sleep(2)
pid, c1, rss1 = a.rss_cpu()
print("after load rss KiB", rss1)
t1 = time.time()
if cls:
    a.click(tabx(a, "Target") + 1, 1, t=0.0)
else:
    a.goto("m")
while time.time() - t1 < 10:
    if "localhost" in a.screen() or "127.0.0" in a.screen():
        break
    time.sleep(0.02)
print("view switch latency", round(time.time() - t1, 2))
a.snap("after load", rows=(0, 24))
time.sleep(5)
pid, ca, _ = a.rss_cpu(); time.sleep(20); pid, cb, rss2 = a.rss_cpu()
print("idle 20s => %.2f%%" % ((cb - ca) / 20.0), "rss", rss2)
a.dump()
t1 = time.time(); a.key("C-q", t=0.4); a.key("Enter", t=0.0)
while a.alive() and time.time() - t1 < 15:
    time.sleep(0.05)
print("quit took", round(time.time() - t1, 2))
