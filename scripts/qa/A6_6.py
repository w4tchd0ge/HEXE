#!/usr/bin/env python3
"""A6: is slowness after a flood probe-specific? Flood 'z' / unterminated OSC during vs after the probe; poll for the quit dialog."""
import sys, os; sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from A6_lib import *
def run(label, start_delay, chunk, total=int(os.environ.get('TOTAL','40000')), term=b''):
    t = T(); t.pump(start_delay); fcntl.fcntl(t.fd, fcntl.F_SETFL, os.O_NONBLOCK)
    sent = 0; t1 = time.time()
    while sent < total and time.time() - t1 < 20:
        try:
            if select.select([], [t.fd], [], .05)[1]: os.write(t.fd, chunk[:4096]); sent += 4096
        except BlockingIOError: pass
        t.pump(.005)
    tflood = time.time() - t1
    n = len(t.raw)
    while True:
        try: os.write(t.fd, term + b"\x11"); break
        except BlockingIOError: t.pump(.1)
    t0 = time.time(); got = None
    while time.time() - t0 < 30:
        t.pump(.2)
        if b"Quit" in t.raw[n:]: got = time.time() - t0; break
    print("%-26s flood took %.1fs; quit dialog after %s; rss %d" % (label, tflood, ("%.1fs" % got) if got else "NEVER(30s)", t.rss()), flush=True)
    t.kill()
which = sys.argv[1:] or ["zd", "za", "od", "oa"]
z = b"z" * 4096; o = b"\x1b]11;" + b"A" * 4090
if "zd" in which: run("z flood DURING probe", .3, z)
if "za" in which: run("z flood AFTER probe", 1.6, z)
if "od" in which: run("OSC flood DURING probe", .3, o, term=b"\x07")
if "oa" in which: run("OSC flood AFTER probe", 1.6, o, term=b"\x07")
