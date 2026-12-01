import sys
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "g3lib.py")).read())
exec(open(HERE + "/g3common.py").read())
s = S(30, 110)
seed(s)
s.send(ALT("9"), .6)
filt(s, "host:localhost")
ln(s, 1, 4, "filter applied")
s.send("x", .5); ln(s, 1, 4, "x clears")
# chips by click
for name in ["proxy", "recast", "4xx"]:
    f = s.find(r"\b%s\b" % name); print(name, f)
f = s.find(r"\brecast\b"); 
y = [p for p in f if p[1] == 3][0]
s.click(y[0] + 2, y[1]); ln(s, 1, 4, "recast chip clicked"); print(title(s))
f = s.find(r"\b4xx\b"); y = [p for p in f if p[1] == 3][0]
s.click(y[0], y[1]); ln(s, 1, 4, "4xx chip clicked"); print(title(s)); print("\n".join(rows(s)))
# palette
s.send(b"\x10", .5); s.send("log filter", .5); ln(s, 0, 30, "palette")
s.send(b"\x1b", .3)
done(s)
