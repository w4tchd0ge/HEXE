import sys, os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v2lib.py")).read())
s = boot(40, 120, nfind=1)
time.sleep(4.5)
s.dbl(75, 3, t=.6); s.send(b"ZZ", .4); sh(s, "dbl title then type ZZ", (2, 5)); print(status(s))
s.send(b"\r", .5)
# double click evidence row opens
ey = [y+1 for y,l in enumerate(s.sc.lines()) if "Evidence " in l[62:] and "Exchange" in l][0]
s.click(75, ey, t=.6); print(s.sc.lines()[22][60:], s.sc.lines()[23][60:]); print(status(s))
q = [x for x in s.find("Response") if x[1] in (22, 23)]; print(q)
q2 = [x for x in s.find("Request") if x[1] in (22, 23)]; print(q2)
if q: s.click(q[0][0] + 1, q[0][1], t=.5); sh(s, "title click response", (22, 27)); print(s.sc.lines()[22][60:], s.sc.lines()[23][60:]); s.click(q2[0][0]+1,q2[0][1],t=.5); print(s.sc.lines()[22][60:], s.sc.lines()[23][60:])
s.kill()
