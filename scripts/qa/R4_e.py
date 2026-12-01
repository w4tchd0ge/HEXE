import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "R4_lib.py")).read())
# usage: R4_e.py rows cols page : render then scroll to end (click pane, End / wheel) and show the tail
rows, cols, pg = int(sys.argv[1]), int(sys.argv[2]), sys.argv[3]
s = r4boot([pg], rows, cols)
x0 = cols // 2 + 1
sel(s, 0, t=.6)
s.send(ALT_R, 3.0)
s.click(x0 + 5, rows - 4, t=.5)
for i in range(40):
    s.wheel(x0 + 5, rows - 4, up=False, n=30)
s.pump(1.0)
resp(s, "after wheel-down " + pg, lo=14, x0=x0 - 1)
s.send(b"\x1b[F", .8)
resp(s, "after End", lo=14, x0=x0 - 1)
s.send(b"\x1b[H", .8)
resp(s, "after Home", lo=14, x0=x0 - 1)
print("leaks", leaks(s.raw), "alive", s.alive())
s.kill()
