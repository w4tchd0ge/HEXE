#!/usr/bin/env python3
"""A6: after a 5000-key flood post-probe, is hexe deaf? Send ^Q, ?, ^P and report screen words."""
import sys, os; sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from A6_lib import *
delay = float(sys.argv[1]); N = int(sys.argv[2]); ans = answer() if len(sys.argv) > 3 else None
t = T(); t.pump(delay, ans); fcntl.fcntl(t.fd, fcntl.F_SETFL, os.O_NONBLOCK)
sent = 0
while sent < N:
    try: sent += os.write(t.fd, b"z" * min(1024, N - sent))
    except BlockingIOError: pass
    t.pump(.005, ans)
t.pump(3, ans)
for name, k in (("ctrl+q", b"\x11"), ("?", b"?"), ("ctrl+p", b"\x10")):
    n = len(t.raw); os.write(t.fd, k); t.pump(1, ans)
    new = re.sub(rb"\x1b\[[0-9;?<>=:]*[ -/]*[@-~]", b"", t.raw[n:]).decode("utf8", "replace")
    print(name, "-> out bytes", len(t.raw) - n, repr(re.sub(r"\s+", " ", new)[:160]))
t.kill()
