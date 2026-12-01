import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r2lib.py")).read())
paths = tuple("/gzip?n=%d" % i for i in range(40)) + tuple("/text?n=%d" % i for i in range(40))
paths = tuple("/x%02d" % i for i in range(60))
s = boot(rows=40, cols=120, paths=paths)
sel(s, 1); s.send(ALT_R, .8)
bad = 0
for rnd in range(6):
    for _ in range(25):
        os.write(s.fd, b"\x1b[B"); time.sleep(.004)
    for _ in range(rnd % 3): os.write(s.fd, b"\x1b[A")
    s.pump(.0)
    s.pump(.9)
    lines = s.sc.lines()
    sel_rows = [l for l in lines[4:21] if "▸" in l]
    body = [l[61:].strip() for l in lines[22:38] if "default" in l[61:]]
    print(rnd, sel_rows[:1] and sel_rows[0].split()[2:5], body)
# jump to end / home quickly
os.write(s.fd, b"\x1b[F"); os.write(s.fd, b"\x1b[H"); os.write(s.fd, b"\x1b[F"); s.pump(1.0)
lines = s.sc.lines()
print([l.split()[2:5] for l in lines[4:21] if "▸" in l], [l[61:].strip() for l in lines[22:38] if "default" in l[61:]])
print("alive", s.alive(), "ctl", s.sc.ctl, "rss", s.rss())
