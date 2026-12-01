#!/usr/bin/env python3
"""A6: 5000 'z' typed after the probe wedges? compare answered vs unanswered probe; inspect process state."""
import sys, os; sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from A6_lib import *
def state(pid):
    try:
        st = open("/proc/%d/stat" % pid).read().split(")")[1].split()
        thr = []
        for tid in os.listdir("/proc/%d/task" % pid):
            try: thr.append((open("/proc/%d/task/%s/comm" % (pid, tid)).read().strip(), open("/proc/%d/task/%s/stat" % (pid, tid)).read().split(")")[1].split()[0], open("/proc/%d/task/%s/wchan" % (pid, tid)).read()))
            except Exception: pass
        return thr
    except Exception as e: return str(e)
for label, ans in (("unanswered", None), ("answered", answer())):
    t = T(); t.pump(1.6, ans); fcntl.fcntl(t.fd, fcntl.F_SETFL, os.O_NONBLOCK)
    sent = 0; nz = 5000
    while sent < nz:
        try: os.write(t.fd, b"z" * min(1024, nz - sent)); sent += min(1024, nz - sent)
        except BlockingIOError: pass
        t.pump(.01, ans)
    n = len(t.raw)
    try: os.write(t.fd, b"\x11")
    except BlockingIOError: pass
    t0 = time.time(); got = None
    while time.time() - t0 < 20:
        t.pump(.2, ans)
        if b"Quit" in t.raw[n:]: got = time.time() - t0; break
    print(label, "quit dialog:", got)
    if not got:
        for th in state(t.pid): print("  thread", th)
        out = t.pump(1)
        print("  output bytes in last 1s:", len(out), "rss", t.rss())
    t.kill()
