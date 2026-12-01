import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r3lib.py")).read())
s = boot(paths=["/big50.bin", "/big50.png"], rows=40, cols=120, keep=False)
s.pump(3); print("history rss", s.rss())
for i, n in enumerate(("big50.bin", "big50.png")):
    sel(s, i); s.send(ALT_R if i == 0 else b"", 4); print(n, "alive", s.alive(), "rss", s.rss()); print(pane(s, 23, 30, 60))
    t0 = time.time(); n0 = len(s.raw)
    s.click(80, 30, t=.5); s.send(CTRL_A, 1.5); print("status", s.sc.lines()[38][55:]); print("last", s.sc.lines()[-1][-90:]); s.send(CTRL_C, 6.0)
    c = osc52(s.raw[n0:]); print("ctrl+a ctrl+c: alive", s.alive(), "rss", s.rss(), "clip sizes", [len(x) for x in c], s.sc.lines()[-1].strip()[-60:])
    t0 = time.time(); drag(s, 70, 28, 100, 36); s.send(b"\x1b[B", .2); print("responsive after: %.2fs" % (time.time() - t0), s.alive())
s.kill()
