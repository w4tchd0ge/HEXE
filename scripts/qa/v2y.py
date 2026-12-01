import sys, os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v2lib.py")).read())
s = boot(24, 80, nfind=2)
time.sleep(2.5)
print("created?", status(s))
sh(s, "80x24 list")
s.send(b"\t", .3); sh(s, "80x24 detail")
for k in range(3): s.send(b"\x1b[B", .1)
s.send(b"\r", .4); s.send(b"\x1b[B", .2); s.send(b"\r", .4)  # open cvss?
sh(s, "80x24 cvss?")
for size in ((16, 60), (8, 20), (60, 200), (16, 60), (24, 80), (4, 10), (40, 120)):
    s.size(*size); s.send(b"", .2); os.kill(s.pid, signal.SIGWINCH); s.pump(.7)
    sh(s, "resize %s" % (size,)); print("alive", s.alive(), status(s)[:100])
s.kill()
