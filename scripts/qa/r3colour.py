import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r3lib.py")).read())
for label, cfg, env, term in (("no color", '[ui]\ncolor = "none"\n', {}, "xterm-256color"), ("16", '[ui]\ncolor = "16"\n', {}, "xterm"), ("NO_COLOR env", "", {"NO_COLOR": "1"}, "xterm-256color"), ("truecolor", "", {"COLORTERM": "truecolor"}, "xterm-256color")):
    s = boot(paths=["/ok.png"], rows=40, cols=120, extra_cfg=cfg, env=env, term=term)
    sel(s, 0); s.send(ALT_R, 1.5)
    cells = [s.cellat(x, 31) for x in range(66, 100)]
    chars = "".join(c.ch for c in cells); fgs = {c.fg for c in cells}; bgs = {c.bg for c in cells}
    print(label, "|", chars[:40], "| fg kinds", sorted({str(f[0]) if f else "none" for f in fgs}), "| distinct fg", len(fgs), "bg", len(bgs), "alive", s.alive())
    s.kill()
