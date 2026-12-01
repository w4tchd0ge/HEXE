#!/usr/bin/env python3
"""EG2: load + idle CPU + RSS + quit timing. usage: eg2_load.py mine|ref N [shell]. Needs origin.py running (18901/18902)."""
import sys, os, threading, http.client
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from eg2lib import *

which = sys.argv[1]; N = int(sys.argv[2]); shell = sys.argv[3] if len(sys.argv) > 3 else "lens"
port = 18940 if which == "mine" else 18941
a = App(MINE if which == "mine" else REF, "eg2l" + which, port, QA + "/runl-" + which, shell=shell)
a.start(); a.walkthrough()
a.goto("m"); a.import_scan(XML1)
pid, c0, rss0 = a.rss_cpu()
print("start pid", pid, "rss KiB", rss0)
T = 8


def w(k):
    c = http.client.HTTPConnection("127.0.0.1", port, timeout=30)
    for i in range(k, N, T):
        h = "localhost:18901" if i % 2 else "127.0.0.2:18902"
        c.request("GET", "http://%s/p%d/x?id=%d&u=%d&q%d=v" % (h, i % 50, i, i % 97, i % 300), headers={"Cookie": "sid=s%d; k%d=v" % (i, i % 40)})
        c.getresponse().read()


ts = [threading.Thread(target=w, args=(k,)) for k in range(T)]
t0 = time.time()
[t.start() for t in ts]
# navigate while loading and measure keystroke -> screen latency
lat = []
i = 0
while any(t.is_alive() for t in ts):
    a.goto("m" if i % 2 == 0 else "t")
    t1 = time.time()
    a.key("Down", t=0.0)
    for _ in range(40):
        s = a.screen()
        time.sleep(0.05)
    a.key(".", t=0.5)
    a.key("Escape", t=0.2)
    i += 1
[t.join() for t in ts]
print("load of", N, "took", round(time.time() - t0, 1), "s; nav loops", i)
time.sleep(2)
pid, c1, rss1 = a.rss_cpu()
print("after load rss KiB", rss1, "cpu ticks", c1)
a.snap("after load", rows=(0, 12))
# input responsiveness
t1 = time.time(); a.goto("m"); a.key("Home", t=0.0)
while "localhost" not in a.screen() and time.time() - t1 < 10: time.sleep(0.05)
print("goto map latency", round(time.time() - t1, 2))
# idle
time.sleep(5)
pid, ca, _ = a.rss_cpu(); time.sleep(20); pid, cb, rss2 = a.rss_cpu()
print("idle 20s cpu ticks", cb - ca, "(100/s => %.2f%%)" % ((cb - ca) / 20.0), "rss KiB", rss2)
# quit timing
t1 = time.time(); a.key("C-q", t=0.4); a.key("Enter", t=0.0)
while a.alive() and time.time() - t1 < 15: time.sleep(0.05)
print("quit took", round(time.time() - t1, 2), "alive" if a.alive() else "gone")
a.dump()
