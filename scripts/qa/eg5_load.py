#!/usr/bin/env python3
"""EG5 stress: 6000 requests through the proxy while navigating the Map (lens), RSS / CPU / quit time.
Then reopen (background build of the history), quit during it; kill -9 and reopen.
usage: eg5_load.py [n]"""
import sys, os, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from eg5lib import *  # noqa

n = int(sys.argv[1]) if len(sys.argv) > 1 else 6000
HOSTS = ["localhost:18901", "127.0.0.2:18902", "127.0.0.1:18901"]
a = App(MINE, "eg5load", 19509, QA + "/load", shell="lens")
a.start(); a.walkthrough()
a.goto("m"); a.import_scan(SCAN_A)
t0 = time.time()
ts = flood(a.port, n, T=8, hosts=HOSTS)
keys = ["Down", "Down", "Right", "Down", "Enter", "Escape", "Up", "Right", "End", "Home", "Left"]
i = 0
lat = []
while any(t.is_alive() for t in ts):
    k0 = time.time()
    a.key(keys[i % len(keys)], t=0.0)
    a.screen()
    lat.append(time.time() - k0)
    time.sleep(0.25)
    i += 1
for t in ts:
    t.join()
el = time.time() - t0
time.sleep(3)
p, cpu0, rss = a.rss_cpu()
print("flood %d req in %.1fs, %d nav keys, max key+capture %.2fs, rss %d KiB" % (n, el, i, max(lat), rss))
a.snap("after flood")
a.goto("m"); a.key("Home"); a.key("Right", t=1.0); a.snap("map after flood")
time.sleep(1)
_, c1, _ = a.rss_cpu(); time.sleep(20); _, c2, rss2 = a.rss_cpu()
print("idle cpu %.1f%% over 20s, rss %d KiB" % ((c2 - c1) / 20.0, rss2))
t1 = time.time()
a.key("C-q", t=0.3); a.key("Enter", t=0.0)
while a.alive() and time.time() - t1 < 30:
    if sh("pgrep", "-f", "--config-dir %s/cfg" % a.d).stdout.strip() == "":
        break
    time.sleep(0.05)
print("quit took %.2fs" % (time.time() - t1))
a.kill()
a.dump()
