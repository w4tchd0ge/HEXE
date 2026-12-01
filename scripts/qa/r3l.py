import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r3lib.py")).read())
proto = sys.argv[1] if len(sys.argv) > 1 else "sixel"
s = boot(paths=["/big3000.png"], rows=40, cols=120, extra_cfg='[render]\nprotocol = "%s"\n' % proto)
sel(s, 0); s.send(ALT_R, 6)
seen = set()
for (r, c) in ((50, 160), (30, 100), (45, 200), (36, 90)):
    s.size(r, c)
    for i in range(30):
        s.pump(.1)
        for x in s.sc.lines():
            if "caling" in x: seen.add(x.strip("│ ")[:60].strip())
    print("size", r, c, "spinner frames seen:", sorted(seen), "alive", s.alive())
s.kill()
