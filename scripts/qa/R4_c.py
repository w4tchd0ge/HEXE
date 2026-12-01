import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "R4_lib.py")).read())
s = r4boot(["/marks2"], 40, 160)
sel(s, 0, t=.6)
n = len(s.raw)
s.send(ALT_R, 1.5)
d = s.raw[n:]
i = d.find(b"u{303}")
print(repr(d[i-120:i+160]))
for i, l in enumerate(s.sc.lines()):
    if 24 <= i <= 36: print(l[80:])
s.kill()
