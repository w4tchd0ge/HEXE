import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r3lib.py")).read())
for f in sys.argv[1].split(","):
    s = boot(paths=["/" + f], rows=40, cols=120)
    sel(s, 0); s.send(ALT_R, 3); s.click(80, 30, t=.8)
    t0 = time.time(); n = len(s.raw); s.send(CTRL_A, 1.0)
    bl = s.sc.lines()[38][60:]
    s.send(CTRL_C, 0.4); print("toast:", s.sc.lines()[-1].strip()[-90:]); s.pump(4)
    c = osc52(s.raw[n:])
    print(f, "ctrl+a border:", bl.strip("━┛ ")[:50], "| clip sizes", [len(x) for x in c], "| last:", s.sc.lines()[-1].strip()[-50:], "| alive", s.alive(), "rss", s.rss(), "%.1fs" % (time.time() - t0))
    s.kill()
