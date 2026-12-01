#!/usr/bin/env python3
"""B5 intercept arming via menu + palette."""
import sys, subprocess, os, shutil
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "b5lib.py")).read())
shutil.rmtree(QA + "/data", ignore_errors=True)
OP = origin()
s = S(40, 120)
s.send(ALT("W"), .8)
print("rss start", s.rss())
p = cli(s, "burst", "ws://127.0.0.1:%d/burst" % OP, wait=False)
t0 = time.time(); lat = []
while p.poll() is None and time.time() - t0 < 120:
    a = time.time(); s.send("j", .01)
    # responsiveness: how long until the screen stops changing? measure pump of single keystroke
    lat.append(time.time() - a); s.pump(.5)
    print("t=%.1f rss=%d" % (time.time() - t0, s.rss()), s.text().split("\n")[2][:60].strip(), flush=True)
print("client:", p.stdout.read(), "elapsed %.1f" % (time.time() - t0))
s.pump(2); print("rss end", s.rss(), "alive", s.alive())
s.show("after flood")
s.send("G", .5); s.show("G")
s.send(ALT("H"), .5); s.send(ALT("W"), .5)
check("still responsive", s.has("WebSockets history"))
