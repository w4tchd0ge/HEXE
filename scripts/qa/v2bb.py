import sys, os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v2lib.py")).read())
a = boot(40, 120, nfind=1)
time.sleep(2)
a.send(b"\t", .3)
# second instance on same data
p2 = freeport()
b = S(40, 120, cfg=cfgfor(p2)); b.port = p2
b.pump(1)
sh(b, "instance B", (1, 6)); print(status(b))
if b.alive():
    go_findings(b); b.pump(1); sh(b, "B findings", (2, 8))
a.kill(); b.kill()
