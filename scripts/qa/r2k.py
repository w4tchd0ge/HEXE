import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r2lib.py")).read())
paths = ("/utf16", "/big50", "/bigbin", "/json")
s = boot(rows=40, cols=120, paths=paths)
sel(s, 1); s.send(ALT_R, .8); resp(s, "utf16", 23, 30)
for i, n in ((2, "big50"), (3, "bigbin")):
    t0 = time.time(); sel(s, i, 0.3)
    while time.time() - t0 < 15 and "Rendering" in s.sc.text() and False: s.pump(.2)
    s.pump(2.5); resp(s, n, 23, 31); print("t", time.time() - t0, "rss", s.rss())
    # UI responsiveness
    t1 = time.time(); s.send(b"\x1b[B", .05); print("responsive")
# rapid toggle
for _ in range(60): os.write(s.fd, ALT_R); time.sleep(.005)
for _ in range(60): os.write(s.fd, ALT_N); time.sleep(.005)
s.pump(1.0); resp(s, "after rapid", 23, 28); print("alive", s.alive(), "ctl", s.sc.ctl)
# resize while rendering
for (r, c) in ((16, 60), (24, 80), (60, 200), (30, 100)): s.size(r, c); s.pump(.5)
print("alive", s.alive(), "ctl", s.sc.ctl)
