#!/usr/bin/env python3
"""EG5 stress: build a big project (n requests over many paths), then
 (1) reopen and open the Map at once: is the first tree partial, does it settle? (builder report)
 (2) reopen and quit during the background build (quit time),
 (3) kill -9 during the build, reopen, check counts.
usage: eg5_big.py mine|ref [n] [phase...]   phases: build open quit kill"""
import sys, os, time, signal
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from eg5lib import *  # noqa
import threading, http.client

which = sys.argv[1]
n = int(sys.argv[2]) if len(sys.argv) > 2 else 10000
phases = sys.argv[3:] or ["build", "open", "quit", "kill"]
BIN = MINE if which == "mine" else REF
D = QA + "/big-" + which
PROJ = QA + "/big-proj"   # shared project built once (by mine)


def flood_paths(port, n, T=8):
    def w(k):
        c = http.client.HTTPConnection("127.0.0.1", port, timeout=30)
        for i in range(k, n, T):
            host = ["localhost:18901", "127.0.0.2:18902"][i % 2]
            try:
                c.request("GET", "http://%s/d%d/p%d?id=%d&q=%d" % (host, i % 40, i % 400, i, i % 7))
                c.getresponse().read()
            except Exception:
                c = http.client.HTTPConnection("127.0.0.1", port, timeout=30)
    ts = [threading.Thread(target=w, args=(k,)) for k in range(T)]
    [t.start() for t in ts]
    [t.join() for t in ts]


def hexe_pid(a):
    p, _, _ = a.rss_cpu()
    return p


def tree(a):
    s = a.screen().splitlines()
    return [l[17:80].rstrip() for l in s[1:12]]


if "build" in phases:
    a = App(MINE, "eg5big", 19510, D, shell="lens", project=PROJ)
    if os.path.exists(PROJ):
        shutil.rmtree(PROJ)
    a.start(); a.walkthrough()
    a.goto("m"); a.import_scan(SCAN_A)
    t0 = time.time(); flood_paths(a.port, n); print("built %d in %.1fs" % (n, time.time() - t0))
    time.sleep(3)
    a.key("C-q", t=0.3); a.key("Enter", t=3); a.kill()

if "open" in phases:
    a = App(BIN, "eg5big", 19510, D, shell="lens", project=PROJ)
    t0 = time.time()
    a.start(wait=0.4)
    a.key("Escape", t=0.1); a.key("Escape", t=0.1)
    a.goto("m")
    snaps = []
    for k in range(12):
        snaps.append((round(time.time() - t0, 1), tree(a), [l[80:160].rstrip() for l in a.screen().splitlines()[:3]]))
        time.sleep(0.5)
    for t, tr, card in snaps[:4] + snaps[-2:]:
        print("t=%.1f card=%s" % (t, card[0][:70]))
        for l in tr[:5]:
            print("     ", l)
    a.key("Home"); a.key("Right", t=1.0)
    print("after reselect:")
    for l in tree(a)[:8]:
        print("     ", l)
    a.key("C-q", t=0.3); a.key("Enter", t=3); a.kill()

if "quit" in phases:
    a = App(BIN, "eg5big", 19510, D, shell="lens", project=PROJ)
    a.start(wait=0.3)
    a.key("Escape", t=0.05)
    a.goto("m")
    s = a.screen()
    print("reading-history hint visible early:", "reading history" in s)
    t1 = time.time()
    a.key("C-q", t=0.2); a.key("Enter", t=0.0)
    while time.time() - t1 < 30 and sh("pgrep", "-f", "--config-dir %s/cfg" % a.d).stdout.strip():
        time.sleep(0.05)
    print("quit during build took %.2fs" % (time.time() - t1))
    a.kill()

if "kill" in phases:
    a = App(BIN, "eg5big", 19510, D, shell="lens", project=PROJ)
    a.start(wait=0.6)
    p = hexe_pid(a)
    os.kill(p, signal.SIGKILL)
    time.sleep(1)
    a.kill()
    a = App(BIN, "eg5big", 19510, D, shell="lens", project=PROJ, fresh=False)
    a.start(wait=4)
    a.walkthrough()
    s = a.screen()
    print("after kill -9 reopen, first lines:")
    for l in s.splitlines()[:6]:
        print("     ", l[:150].rstrip())
    a.goto("m"); time.sleep(2)
    for l in tree(a)[:6]:
        print("     ", l)
    a.key("C-q", t=0.3); a.key("Enter", t=3); a.kill()
