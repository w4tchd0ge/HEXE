#!/usr/bin/env python3
"""B5 intercept arming via menu + palette."""
import sys, subprocess, os, shutil
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "b5lib.py")).read())
shutil.rmtree(QA + "/data", ignore_errors=True)
OP = origin()
s = S(40, 120)
s.send(ALT("W"), .6)
print("rss0", s.rss())
p = subprocess.Popen([sys.executable, HERE + "/b5many.py", str(s.port), "ws://127.0.0.1:%d/many" % OP, "300", "10"], stdout=subprocess.PIPE, text=True); _procs.append(p)
t0 = time.time()
while p.poll() is None and time.time() - t0 < 120: s.pump(.3)
print("client:", p.stdout.read(), "%.1fs" % (time.time() - t0), "rss", s.rss(), "alive", s.alive())
s.pump(2); print(s.text().split("\n")[2])
