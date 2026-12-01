import sys, os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v2lib.py")).read())
fresh()
op, log = vorigin()
s = mk(40, 120)
N = int(os.environ.get("N", 320))
for i in range(6): curl(s, "http://127.0.0.1:%d/p%d/x?q=%d" % (op, i, i))
s.send(b"\x1bp"); s.click(30, 6)
t0 = time.time()
for i in range(N):
    os.write(s.fd, ALT_F); s.pump(.02)
s.pump(2)
print("created in", time.time() - t0, "rss", s.rss(), status(s))
go_findings(s); s.pump(1)
sh(s, "findings", (1, 10))
# page down
for k in range(3): s.send(b"\x1b[6~", .3)
sh(s, "pgdn", (1, 12))
s.send(b"\x1b[F", .6); sh(s, "end", (1, 40)); 
s.send(b"\x1b[H", .6); sh(s, "home", (1, 6))
print("alive", s.alive(), "rss", s.rss())
# responsiveness: filter + sort + page
t0=time.time(); s.send(b"/", .1); s.send(b"p3", .1); s.pump(1.0); print("filter p3", time.time()-t0); sh(s, "filtered", (2,6))
s.send(b"\x1b", .3); s.send(b"x", .3)
t0=time.time()
for i in range(60): os.write(s.fd, b"\x1b[6~")
s.pump(1.5); print("60 pgdn", time.time()-t0, "rss", s.rss()); sh(s, "pg", (2,8))
print(status(s))
s.kill()
