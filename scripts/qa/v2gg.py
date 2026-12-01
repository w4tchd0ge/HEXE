import sys, os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v2lib.py")).read())
s = boot(16, 60, nfind=1)
time.sleep(2.5)
print(status(s))
sh(s, "60x16 start")
s.send(b"\t", .3); sh(s, "detail focus")
for i in range(8): s.send(b"\x1b[B", .1)
s.send(b"\r", .5); sh(s, "desc enter -> viewer"); print(status(s))
s.send(b"hello md", .3); sh(s, "typed")
s.send(b"\x1b", .5); sh(s, "esc -> back"); print(status(s))
# click the other card in the deck title
t = [l for l in s.sc.lines() if "Detail" in l][0]; print(repr(t))
p = s.find("Description")
print(p)
for q in p:
    if q[1] <= 9:
        s.click(q[0] + 2, q[1], t=.5); sh(s, "clicked deck title"); break
# evidence viewer in deck
for i in range(3): s.send(b"\x1b[B", .1)
s.send(b"\r", .5); sh(s, "evidence?"); print(status(s))
s.send(b"\x1b[1;3C", .5); sh(s, "evidence resp")
tt = s.find("Response")
print(tt)
s.kill()
