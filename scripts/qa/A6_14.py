#!/usr/bin/env python3
"""A6: flood N 'z' (post-probe), then ^Q ^Q (dialog, confirm); time until the process exits. Measures key-processing rate (baseline, not probe-specific)."""
import sys, os; sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from A6_lib import *
N = int(sys.argv[1]); d = float(sys.argv[2]) if len(sys.argv) > 2 else 1.6
t = T(env={"TERM": os.environ.get("A6TERM", "xterm-256color"), **({"HEXE_TEST_PROBE_CAP_MS": os.environ["CAP"]} if "CAP" in os.environ else {})}); t.pump(d); fcntl.fcntl(t.fd, fcntl.F_SETFL, os.O_NONBLOCK)
sent = 0; t0 = time.time()
while sent < N:
    try: sent += os.write(t.fd, b"z" * min(1024, N - sent))
    except BlockingIOError: pass
    t.pump(.002)
for k in (b"\x11", b"\x11"):
    while True:
        try: os.write(t.fd, k); break
        except BlockingIOError: t.pump(.05)
    t.pump(1.6)   # the quit dialog swallows input for its first second
st = t.wait(int(os.environ.get("W","8")))
print("N=%d delay=%.1f: exit status %s after %.1fs total" % (N, d, st, time.time() - t0))
t.kill()
