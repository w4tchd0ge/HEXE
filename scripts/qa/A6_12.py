#!/usr/bin/env python3
"""A6: after a 5000-key flood, press Ctrl+Q every 2 s for 60 s; when (if) does the quit dialog show? usage: A6_12.py delay N [ans]"""
import sys, os; sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from A6_lib import *
delay = float(sys.argv[1]); N = int(sys.argv[2]); ans = answer() if len(sys.argv) > 3 else None
t = T(); t.pump(delay, ans); fcntl.fcntl(t.fd, fcntl.F_SETFL, os.O_NONBLOCK)
sent = 0
while sent < N:
    try: sent += os.write(t.fd, b"z" * min(1024, N - sent))
    except BlockingIOError: pass
    t.pump(.005, ans)
t0 = time.time()
for i in range(30):
    n = len(t.raw)
    try: os.write(t.fd, b"\x11")
    except BlockingIOError: pass
    t.pump(2, ans)
    if b"Quit" in t.raw[n:]: print("dialog at %.1fs after flood (try %d)" % (time.time() - t0, i + 1)); break
else: print("NEVER in 60s")
t.kill()
