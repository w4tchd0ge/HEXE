#!/usr/bin/env python3
"""EG5 builder report: under load, does a freshly opened Map sit on an early, partial tree, and do
the first open's folders stay as they were? Opens the Map for the first time while a flood runs,
then compares the tree's totals with Traffic's count once the flood is over.
usage: eg5_underload.py mine|ref [n] [runs]"""
import sys, os, time, re
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from eg5lib import *  # noqa

which = sys.argv[1]
n = int(sys.argv[2]) if len(sys.argv) > 2 else 3000
runs = int(sys.argv[3]) if len(sys.argv) > 3 else 3
HOSTS = ["localhost:18901", "127.0.0.2:18902", "127.0.0.1:18901"]
import threading, http.client


def slow_flood(port, n, rate=200):
    """n requests at ~rate/s, every one a new path under a few folders, on one host."""
    def w(k, T):
        c = http.client.HTTPConnection("127.0.0.1", port, timeout=30)
        for i in range(k, n, T):
            try:
                c.request("GET", "http://localhost:18901/f%d/n%d?id=%d" % (i % 12, i, i))
                c.getresponse().read()
            except Exception:
                c = http.client.HTTPConnection("127.0.0.1", port, timeout=30)
            time.sleep(T / float(rate))
    ts = [threading.Thread(target=w, args=(k, 4)) for k in range(4)]
    [t.start() for t in ts]
    return ts


for r in range(runs):
    a = App(MINE if which == "mine" else REF, "eg5ul" + which, 19512, QA + "/ul-" + which, shell="lens")
    a.start(); a.walkthrough()
    ts = slow_flood(a.port, n)
    time.sleep(1.0 + 2.0 * r)
    a.goto("m")
    first = [l[17:80].rstrip() for l in a.screen().splitlines()[2:8]]
    for t in ts:
        t.join()
    time.sleep(4)
    s = a.screen().splitlines()
    traffic = [l for l in s if "Traffic" in l][0][:17]
    later = [l[17:80].rstrip() for l in s[2:18]]
    tot = sum(int(m.group(1)) for l in later for m in [re.search(r"\s(\d+) ▄", l)] if m and ("▶ " in l or "▼ " in l) and l.strip().startswith(("▶", "▼", "▸")) and "    ▼" not in l[:6])
    print("run %d (opened %.1fs into the flood): %s" % (r, 1.0 + 2.0 * r, traffic.strip()))
    print("   first:", first[:3])
    print("   later:", later)
    a.key("C-q", t=0.3); a.key("Enter", t=2); a.kill()
