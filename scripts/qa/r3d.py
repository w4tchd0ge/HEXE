import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r3lib.py")).read())
names = sys.argv[1].split(",")
wait = float(sys.argv[3]) if len(sys.argv) > 3 else 2.0
s = boot(paths=["/" + n for n in names], rows=40, cols=120, extra_cfg=sys.argv[2] if len(sys.argv) > 2 else "")
sel(s, 0); s.send(ALT_R, wait)
for i, n in enumerate(names):
    if i: sel(s, i, t=wait)
    t0 = time.time(); print("-----", n, "alive", s.alive(), "rss", s.rss()); print(pane(s, 23, 39, 60))
s.kill()
