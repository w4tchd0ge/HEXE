import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r2lib.py")).read())
s = boot(rows=40, cols=120, paths=("/json", "/big50"))
sel(s, 1); s.send(ALT_R, .8)
t0 = time.time(); sel(s, 2, 0.2)
done = None
while time.time() - t0 < 40:
    s.pump(.5)
    if "Rendering" not in s.sc.text() and done is None: done = time.time() - t0; break
print("render finished after", done)
resp(s, "big50", 23, 32)
s.send(b"\x1b[B", .05)
os.write(s.fd, ALT_R); s.pump(.5); os.write(s.fd, ALT_R); s.pump(.5)
resp(s, "toggle back", 23, 28)
print("alive", s.alive(), "rss", s.rss())
