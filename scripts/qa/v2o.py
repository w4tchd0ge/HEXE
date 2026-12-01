import sys, os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v2lib.py")).read())
s = boot(40, 120)
R = (1, 22)
st(s, "start", R)
s.send(b"\t", .3)
st(s, "detail focus", R)
# edit title
s.send(b"\r", .3); st(s, "title edit", (1,6))
s.send(b"\x15", .1); s.send("My XSS \x1b[31mred\x07 ‮evil".encode(), .3); st(s, "typed", (1,6))
s.send(b"\r", .6); st(s, "saved", (1,6))
s.kill()
