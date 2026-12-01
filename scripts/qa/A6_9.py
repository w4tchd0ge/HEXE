#!/usr/bin/env python3
"""A6: flood of N 'z' keys then Ctrl+Q: drain until quiet, then expect the quit dialog (no wedge). usage: A6_9.py delay N"""
import sys, os; sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from A6_lib import *
delay = float(sys.argv[1]); N = int(sys.argv[2])
t = T(); t.pump(delay); fcntl.fcntl(t.fd, fcntl.F_SETFL, os.O_NONBLOCK)
sent = 0; t1 = time.time()
while sent < N:
    try: sent += os.write(t.fd, b"z" * min(1024, N - sent))
    except BlockingIOError: pass
    t.pump(.005)
quiet = time.time()
while time.time() - quiet < 1.0 and time.time() - t1 < 120:
    if t.pump(.1): quiet = time.time()
print("delay %.1f N %d: drained after %.1fs" % (delay, N, time.time() - t1)); n = len(t.raw)
while True:
    try: os.write(t.fd, b"\x11"); break
    except BlockingIOError: t.pump(.1)
t.pump(2)
print(" quit dialog:", b"Quit" in t.raw[n:], "rss", t.rss())
t.kill()
