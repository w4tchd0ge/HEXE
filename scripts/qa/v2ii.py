import sys, os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v2lib.py")).read())
s = boot(40, 120, nfind=1)
time.sleep(2.5)
rclick(s, 20, 6); sh(s, "hdr rclick", (5, 22)); s.send(ESC, .3)
rclick(s, 20, 7); sh(s, "row rclick", (5, 22)); s.send(ESC, .3)
rclick(s, 75, 4); sh(s, "detail status rclick", (3, 22)); s.send(ESC, .3)
s.dbl(75, 3, t=.5); sh(s, "dbl title", (2, 5)); print(status(s)); s.send(ESC, .3)
# evidence row click + title toggle
ey = [y+1 for y,l in enumerate(s.sc.lines()) if "Evidence " in l[62:] and "Exchange" in l][0]
s.click(75, ey, t=.6); sh(s, "evidence click", (22, 26))
q = s.find("Response")
q = [x for x in q if x[1] == 23 or x[1] == 22]
print(q)
if q: s.click(q[0][0] + 1, q[0][1], t=.5); sh(s, "title click response", (22, 27))
q = [x for x in s.find("Request") if x[1] in (22, 23)]
if q: s.click(q[0][0] + 1, q[0][1], t=.5); sh(s, "title click request", (22, 27))
# triple click in viewer line
s.click(70, 24); s.click(70, 24); s.click(70, 24); print(status(s))
sh(s, "triple", (22, 27))
s.kill()
