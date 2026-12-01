#!/usr/bin/env python3
"""H3: panic hook restore (app-level HEXE_TEST_PANIC)."""
import sys, os, time
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "h3lib.py")).read())
s = S(30, 100, env={"HEXE_TEST_PANIC": "1"})
s.pump(1.0); t0 = time.time()
while s.alive() and time.time() - t0 < 20: s.pump(.5)
print("exited after", round(time.time() - t0, 1))
a = s.alive()
print("alive", a, getattr(s, "status", None))
print(s.raw[-300:])
s.kill()
