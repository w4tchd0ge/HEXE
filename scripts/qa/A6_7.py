#!/usr/bin/env python3
"""A6: does a handful of 'z' keys, typed after the probe, swallow Ctrl+Q? (baseline vs probe)"""
import sys, os; sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from A6_lib import *
for delay in (1.6,):
    for nz in (2000, 5000, 10000):
        t = T(); t.pump(delay); fcntl.fcntl(t.fd, fcntl.F_SETFL, os.O_NONBLOCK)
        sent = 0
        while sent < nz:
            try: os.write(t.fd, b"z" * min(1024, nz - sent)); sent += min(1024, nz - sent)
            except BlockingIOError: pass
            t.pump(.01)
        n = len(t.raw)
        while True:
            try: os.write(t.fd, b"\x11"); break
            except BlockingIOError: t.pump(.1)
        t0 = time.time(); got = None
        while time.time() - t0 < 60:
            t.pump(.2)
            if b"Quit" in t.raw[n:]: got = time.time() - t0; break
        print("delay %.1f  z x%-6d quit dialog after %s" % (delay, nz, ("%.1fs" % got) if got else "NEVER"), flush=True)
        t.kill()
