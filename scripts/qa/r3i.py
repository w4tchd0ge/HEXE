import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r3lib.py")).read())
names = sys.argv[1].split(",")
s = boot(paths=["/" + n for n in names], rows=40, cols=120)
sel(s, 0); s.send(ALT_R, .8)
for i, n in enumerate(names):
    n0 = len(s.raw); c0 = s.sc.ctl
    if i: sel(s, i, t=1.0)
    seg = s.raw[n0:]
    print("=====", n, "alive", s.alive(), "ctl delta", s.sc.ctl - c0, "ESC[2J in out:", seg.count(b"\x1b[2J"), "osc0:", seg.count(b"\x1b]0;"), "osc52:", seg.count(b"\x1b]52;c;QUJD"), "BEL", seg.count(b"\x07"))
    print(pane(s, 23, 29, 60))
s.kill()
