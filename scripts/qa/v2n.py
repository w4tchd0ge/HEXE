import sys, os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v2lib.py")).read())
fresh()
op, log = vorigin()
s = mk(40, 120)
curl(s, "http://127.0.0.1:%d/p/x?q=0" % op)
s.send(b"\x1bp"); s.click(30, 6)
for i in range(40):
    os.write(s.fd, ALT_F); s.pump(.05)
s.pump(1)
go_findings(s); s.send(b"\t", .3)
sh(s, "detail", (1, 22)); print(status(s))
s.send(b"\x1b[F", .5); sh(s, "end", (1, 40))
s.kill()
