import sys
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "g3lib.py")).read())
exec(open(HERE + "/g3common.py").read())
s = S(30, 110)
seed(s)
s.send(ALT("9"), .6)
# all chips on at 110, then shrink
for nm in ["proxy", "recast", "ritual", "2xx", "3xx", "4xx", "5xx"]:
    f = [p for p in s.find(r"\b%s\b" % nm) if p[1] == 3]
    if f: s.click(f[0][0], f[0][1], t=.15)
s.pump(.4); ln(s, 1, 4, "all chips on 110"); print(title(s))
for (r, c) in [(16, 60), (24, 80), (20, 70)]:
    s.size(r, c); s.pump(.6); ln(s, 0, 5, "all chips on %dx%d" % (r, c))
# open field w/ typed text at 60
s.size(16, 60); s.pump(.4); s.send("/", .3); ln(s, 1, 3, "60 field open all chips on"); s.send("abc", .3); ln(s, 1, 3, "typed")
s.send(b"\x1b", .3); s.send("x", .4); ln(s, 1, 4, "x")
# 33 pauses
s.size(30, 110); s.pump(.5)
for i in range(34):
    s.send("p", .15); curl(s, "/sp%d" % i); s.send("p", .15)
    if i in (30, 31, 32, 33): print(i, s.sc.lines()[-1].strip()[-90:], "|", re.sub(r"[━]+", "━", title(s))[:60])
done(s)
