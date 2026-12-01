#!/usr/bin/env python3
"""EG2: reopen a big project: answers during/after the background build; quit during the build.
usage: eg2_big.py fill N | reopen | quitearly DELAY   (always the 'mine' binary; project in target/qa-eg2/big)"""
import sys, os, threading, http.client
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from eg2lib import *

mode = sys.argv[1]
d = QA + "/big"
port = 18950
if mode == "fill":
    N = int(sys.argv[2])
    a = App(MINE, "eg2b", port, d)
    a.start(); a.walkthrough()
    a.goto("m"); a.import_scan(XML1); a.import_scan(XML2)
    T = 8

    def w(k):
        c = http.client.HTTPConnection("127.0.0.1", port, timeout=30)
        for i in range(k, N, T):
            h = ["localhost:18901", "127.0.0.2:18902", "127.0.0.4:18901"][i % 3]
            c.request("GET", "http://%s/p%d/x?id=%d&u=%d&q%d=v" % (h, i % 50, i, i % 97, i % 300), headers={"Cookie": "sid=s%d; k%d=v" % (i, i % 40)})
            c.getresponse().read()
    ts = [threading.Thread(target=w, args=(k,)) for k in range(T)]
    [t.start() for t in ts]; [t.join() for t in ts]
    time.sleep(2)
    a.snap("filled", rows=(0, 6)); print(a.screen().splitlines()[2])
    a.key("C-q"); a.key("Enter", t=3)
    print("alive after quit:", a.alive())
else:
    a = App(MINE, "eg2b", port, d, fresh=False)
    t0 = time.time()
    a.start(wait=0.0)
    if mode == "quitearly":
        time.sleep(float(sys.argv[2]))
        # walkthrough may block quit dialog: Esc then ctrl+q Enter
        t1 = time.time(); a.key("Escape", t=0.0); a.key("C-q", t=0.3); a.key("Enter", t=0.0)
        while a.alive() and time.time() - t1 < 20: time.sleep(0.05)
        print("quit-early(%s) took %.2f s" % (sys.argv[2], time.time() - t1), "alive" if a.alive() else "gone")
        sys.exit()
    # answers at +1.5s, +4s, +10s, +20s
    a.walkthrough()
    for step, at in enumerate([0.5, 3, 10, 25]):
        while time.time() - t0 < at: time.sleep(0.05)
        a.goto("m"); a.key("Home", t=0.0)
        s = ""
        t1 = time.time()
        while time.time() - t1 < 8:
            s = a.screen()
            if "Services" in s: break
            time.sleep(0.1)
        a.snap("t+%.1f card" % (time.time() - t0), rows=(0, 22))
        a.key(".", t=1.0); a.snap("t+%.1f pivot" % (time.time() - t0), rows=(6, 22)); a.key("Escape")
        a.goto("t"); a.key("Home", "Down", t=1.2); a.snap("t+%.1f traffic derived" % (time.time() - t0), rows=(0, 12))
        a.key(".", t=1.2); a.snap("t+%.1f traffic pivot" % (time.time() - t0), rows=(0, 22)); a.key("Escape")
    pid, c, rss = a.rss_cpu(); print("rss", rss)
    t1 = time.time(); a.key("C-q", t=0.3); a.key("Enter", t=0.0)
    while a.alive() and time.time() - t1 < 20: time.sleep(0.05)
    print("quit took %.2f" % (time.time() - t1))
    a.dump(); print(a.d + "/out.txt")
