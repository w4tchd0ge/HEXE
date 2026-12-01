import sys
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "g3lib.py")).read())
exec(open(HERE + "/g3common.py").read())
s = S(30, 110)
curl(s, "/a?x=1"); curl(s, "/nf")
s.send(ALT("9"), .6)
s.send("p", .5); ln(s, 1, 2, "paused title")
t = s.find(r"paused"); print(t); c = s.cellat(*t[0]); print("paused cell", c.fg, c.at)
print("status bar:", s.sc.lines()[-1])
print("tab line:", s.sc.lines()[0])
curl(s, "/p1"); curl(s, "/p2", "POST")
ln(s, 1, 2, "after 2 paused reqs"); print("\n".join(rows(s)))
# tab label colour on other tab
s.send(ALT("2"), .5)
l0 = s.sc.lines()[0]; x = l0.index("Logger") + 1; c = s.cellat(x, 1); print("Logger tab cell on proxy tab:", c.fg, c.bg, c.at)
x2 = l0.index("Proxy") + 1; c = s.cellat(x2, 1); print("Proxy tab cell:", c.fg, c.bg, c.at)
s.send(ALT("9"), .5)
# resume with border button
bx = s.find(r"resume"); print("resume btn", bx)
s.click(bx[0][0] + 1, bx[0][1]); ln(s, 1, 2, "resumed"); print("status:", s.sc.lines()[-1])
curl(s, "/after")
print(title(s)); print("\n".join(rows(s)))
# show all
s.send(b"\x10", .4); s.send("Show cleared", .4); s.send("\r", .6)
print(title(s)); print("\n".join(rows(s)))
# alt+p from message pane
s.send(b"\x1b[B", .3); s.send("\r", .5); ln(s,0,3,"after enter"); 
s.send(ALT("p"), .5); print(title(s)); print("alt+p from pane:", s.sc.lines()[-1])
s.send(ALT("p"), .5); print(title(s)); print(s.sc.lines()[-1])
s.send("p", .5); print("p in pane:", title(s))
done(s)
