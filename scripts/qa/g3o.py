import sys
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "g3lib.py")).read())
exec(open(HERE + "/g3common.py").read())
s = S(40, 120)
seed(s)
s.send(ALT("9"), .6)
s.send("?", .6); ln(s, 0, 40, "help")
for i in range(6):
    s.send(b"\x1b[6~", .2)
ln(s, 0, 40, "help scrolled")
s.send(b"\x1b", .3)
for (r, c) in [(16, 60), (24, 80), (40, 120), (60, 200), (8, 20), (15, 59)]:
    s.size(r, c); s.pump(.7)
    ln(s, 0, r, "size %dx%d" % (r, c)); print("alive", s.alive())
    if (r, c) == (16, 60):
        s.send("p", .4); ln(s, 0, 4, "60x16 paused"); s.send("p", .3)
        print("status col whole:", "Status" in s.text())
s.size(40, 120); s.pump(.5)
print("alive", s.alive()); ln(s, 0, 5, "restored")
done(s)
