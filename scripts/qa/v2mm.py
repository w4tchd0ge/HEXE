import sys, os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v2lib.py")).read())
s = boot(40, 120, nfind=5)
s.send(b"\t", .2); s.send(b"\x1b[B\x1b[B", .1); s.send(b"\x1b[C", .1)   # an edit right before the kill
s.kill()
time.sleep(.5)
s2 = mk(40, 120); print("restart alive:", s2.alive()); print(s2.text()[:300] if not s2.alive() else "")
go_findings(s2); s2.pump(1); sh(s2, "after kill -9", (2, 12))
s2.kill()
