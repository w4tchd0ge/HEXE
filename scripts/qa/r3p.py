import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r3lib.py")).read())
s = boot(paths=["/lines.txt"], rows=40, cols=120)
sel(s, 0); s.pump(.5)
L = s.sc.lines()[29].index("line01") + 1
print("inner left", L)
e6_at(s, "proxy history response", "line01", 118)
s.send(b"\x12", 1.0)   # ctrl+r -> recast
x = s.sc.lines()[0].index("Recast") + 2
s.click(x, 1, t=.8)
s.send(b"\x1b[32;5u", 2.5); e6_at(s, "recast response", "line01", 118, xmin=60); e6_at(s, "recast request", "Host:", 58, dx0=2, dx1=10, dy=1)
print(pane(s, 1, 40))
s.kill()
