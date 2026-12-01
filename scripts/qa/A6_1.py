#!/usr/bin/env python3
"""A6: first frame and quit with a never-answering, fast and slow fake terminal."""
import sys, os; sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from A6_lib import *
print("== never answers")
t = T(); t.pump(2.0)
print("first frame %.3fs queries %s" % (t.first or -1, seen_queries(t.raw)))
t0 = time.time(); t.send(b"\x11", .1); print("exit after ^Q at 2.1s (probe still running):", t.wait(2) is not None, "%.2fs" % (time.time() - t0)); t.kill()
print("== answers all fast")
t = T(); t.pump(1.0, answer()); print("first %.3f" % (t.first or -1))
t.send(b"\x11", .5); print("quit", t.wait(2) is not None); t.kill()
print("== slow 0.5s answers")
t = T()
def slow(t, o):
    if Q["osc11"] in o: time.sleep(.5); os.write(t.fd, b"\x1b]11;rgb:ffff/ffff/ffff\x1b\\\x1b[?62;c")
t.pump(1.5, slow); print("first %.3f" % (t.first or -1)); t.send(b"\x11", .5); print("quit", t.wait(2) is not None); t.kill()
