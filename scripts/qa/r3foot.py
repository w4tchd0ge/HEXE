import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r3lib.py")).read())
s = boot(paths=["/ok.png", "/fav16.png"], rows=24, cols=80, extra_cfg='[render]\nprotocol = "halfblocks"\n')
sel(s, 0); s.send(ALT_R, 1.5)
for (r, c) in ((24, 80), (24, 70), (24, 64), (30, 60), (24, 60), (16, 60), (40, 100)):
    s.size(r, c); s.pump(1.0)
    L = s.sc.lines()
    f = [l for l in L if "px" in l and "Request" not in l and "HTTP" not in l and "Ln" not in l]
    print((r, c), "alive", s.alive(), "|", [x.strip() for x in f[-2:]])
s.size(24, 80); s.pump(.8)
print(pane(s, 1, 24))
s.kill()
