import sys, os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v2lib.py")).read())
s = boot(40, 120, nfind=1)
time.sleep(3)
s.send(b"\t", .3)
for i in range(8): s.send(b"\x1b[B", .12)   # Description
s.send(b"\r", .6)
s.send(b"unsaved-at-quit text", .4)
sh(s, "typed", (22, 26)); print(status(s))
s.send(b"\x11", .8); sh(s, "after ctrl+q", (1, 40)); print(status(s))
for i in range(3):
    if s.alive(): s.send(b"\r", .8)
print("alive after quit?", s.alive())
sh(s, "end", (1, 40))
s.kill()
# restart on same state
s2 = mk(40, 120)
go_findings(s2); s2.pump(1)
sh(s2, "restarted", (1, 22))
s2.send(b"\t", .3)
for i in range(8): s2.send(b"\x1b[B", .12)
sh(s2, "desc row", (3, 22))
s2.send(b"\x1b[B\x1b[B\x1b[B", .3); s2.send(b"\r", .6); sh(s2, "evidence", (20, 40))
s2.kill()
