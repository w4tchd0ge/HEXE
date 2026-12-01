import sys
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "g3lib.py")).read())
exec(open(HERE + "/g3common.py").read())
s = S(30, 110)
seed(s)
s.send(ALT("9"), .6)
def pal(q):
    s.send(b"\x10", .4); s.send(q, .4); s.send("\r", .6)
for q in ["hide static assets", "only with parameters", "only in scope", "Cycle history MIME"]:
    pal(q); ln(s,0,3,q); print(title(s))
# filter bar when open and empty with toggles on
s.send("/", .4); ln(s,2,3,"open field w/ toggles")
s.send(b"\x1b", .3)
s.size(16, 60); s.pump(.6); ln(s,0,8,"60x16 toggles on")
s.send("x", .5); ln(s,0,8,"cleared")
done(s)
