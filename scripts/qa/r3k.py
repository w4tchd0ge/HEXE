import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r3lib.py")).read())
s = boot(paths=["/big3000.png", "/ok.png", "/text.svg"], rows=40, cols=120, extra_cfg='[render]\nprotocol = "sixel"\n')
sel(s, 0); s.send(ALT_R, .15)
for i in range(6):
    s.pump(.15); l = [x[60:] for x in s.sc.lines()[22:39] if "caling" in x or "endering" in x]
    print("spinner?", l)
s.pump(4)
sel(s, 1)
for (r, c) in ((40, 120), (30, 80), (16, 60), (12, 40), (8, 20), (5, 12), (80, 300), (3, 10), (40, 120)):
    s.size(r, c); s.pump(1.2)
    print("=== size", r, c, "alive", s.alive())
    for i, l in enumerate(s.sc.lines()):
        if "px" in l and ("builtin" in l or "·" in l) and "Request" not in l and "HTTP" not in l: print("  footer row", i + 1, repr(l.strip()[-70:]))
    if r in (16, 12, 8): print("\n".join(s.sc.lines()))
sel(s, 2); s.pump(1)
s.kill()
