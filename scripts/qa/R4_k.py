import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "R4_lib.py")).read())
# usage: R4_k.py rows cols page : Recast route (Ctrl+R, send with Ctrl+Space), Render, Alt+N/F6, resize reflow timing, form-style check
rows, cols, pg = int(sys.argv[1]), int(sys.argv[2]), sys.argv[3]
s = r4boot([pg], rows, cols)
sel(s, 0, t=.6)
s.send(b"\x12", 1.0)  # ctrl+r
m = find_marker(s, "Recast")
s.click(m[0] + 2, 1, t=1.0)
sh(s, "recast tab", rows=(1, rows))
s.send(b"\x00", 3.0)  # ctrl+space
sh(s, "recast sent")
s.send(ALT_R, 1.5)
sh(s, "recast render")
print("F6/AltN:")
for k in (b"\x1b[17~", b"\x1bn"):
    s.send(k, .8)
    print([l for l in s.sc.lines() if "HTML" in l and ("·" in l)][:2])
# style check of lines in text mode
s.send(b"\x1bn", .8)
for y, l in enumerate(s.sc.lines(), 1):
    if "form " in l or "[input" in l or "[hidden" in l:
        c = s.cellat(l.index("form ") + 1 if "form " in l else l.index("[") + 1, y)
        print(y, repr(l.strip()[:50]), "fg", c.fg, "at", sorted(c.at))
# resize reflow
for (r, c) in ((rows + 10, cols + 40), (rows, cols), (15, 60), (8, 20), (rows, cols)):
    t = time.time()
    s.size(r, c)
    s.pump(.1)
    snap = []
    for i in range(10):
        s.pump(.1)
    sh(s, "resized %dx%d" % (c, r))
print("leaks", leaks(s.raw), "alive", s.alive())
s.kill()
