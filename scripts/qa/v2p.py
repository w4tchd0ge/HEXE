import sys, os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v2lib.py")).read())
s = boot(40, 120)
R = (2, 8)
time.sleep(3)
s.click(75, 4, t=.6)   # on Status row, 'Confirmed'?
p = s.find("Confirmed")
print(p)
s.click(p[-1][0] + 2, p[-1][1], t=.6); st(s, "click Confirmed", R)
s.send(b"\t", .3)   # focus detail
s.send(b"\x1b[B", .2); s.send(b"\x1b[B", .2)  # to severity? (rows: title,status,severity)
st(s, "severity row", R)
s.send(b"\x1b[C", .5); st(s, "right sev", R)
s.send(b"\x1b[C", .5); st(s, "right sev", R)
p = s.find("Critical"); s.click(p[-1][0]+2, p[-1][1], t=.6); st(s, "click Critical", R)
# status left/right
s.send(b"\x1b[A", .2); s.send(b"\x1b[C", .5); st(s, "status right", R)
s.send(b"\x1b[D", .5); s.send(b"\x1b[D", .5); st(s, "status left x2 (wrap?)", R)
s.send(b"s", .5); st(s, "status menu", (2, 16))
s.send(ESC, .3)
s.kill()
