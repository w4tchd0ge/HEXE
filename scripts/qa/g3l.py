import sys
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "g3lib.py")).read())
exec(open(HERE + "/g3common.py").read())
s = S(40, 120)
seed(s)
s.send(ALT("9"), .6)
r = s.find(r"/nf")[0]
s.click(r[0], r[1], b=2, t=.1)
print("loading after 0.1s:", s.text().count("loading"))
s.pump(3); print("loading after 3s:", s.text().count("loading"))
s.send(b"\x1b", .3)
# left click select then right click
r2 = s.find(r"/err")[0]
s.click(r2[0], r2[1]); s.click(r2[0], r2[1], b=2, t=.1)
print("loading after select+rclick:", s.text().count("loading"))
s.send(b"\x1b", .3)
r3 = s.find(r"/redir")[0]
s.click(r3[0], r3[1], b=2, t=.1)
print("loading after rclick on other unselected row:", s.text().count("loading"))
s.pump(2); print("later:", s.text().count("loading"))
s.send(b"\x1b", .3)
done(s)
