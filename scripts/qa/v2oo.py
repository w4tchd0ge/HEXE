import sys, os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v2lib.py")).read())
fresh()
op, log = vorigin()
s = mk(40, 120)
curl(s, "http://127.0.0.1:%d/a/b?x=1" % op)
s.send(b"\x1bp"); s.click(30, 6); s.pump(.5)
# select MARKER in response pane (line 6 of response: '<html>hello MARKER /a/b?x=1</html>')
ln = [y+1 for y,l in enumerate(s.sc.lines()) if "hello MARKER" in l][0]
x = s.sc.lines()[ln-1].index("MARKER") + 1
drag(s, x, ln, x + 5, ln)
print(s.sc.lines()[38][60:])
os.write(s.fd, ALT_F); s.pump(.6); print(status(s))
go_findings(s); s.send(b"\t", .3); s.send(b"\x1b[F", .3)
sh(s, "ev row", (12, 16))
s.send(b"\r", .6); s.send(b"\x1b[1;3C", .6)
sh(s, "response ev", (23, 32))
for y in range(24, 33):
    l = s.sc.lines()[y-1]
    if "MARKER" in l:
        xx = l.index("MARKER") + 1
        print("MARKER cells bg:", [s.cellat(xx + k, y).bg for k in range(6)], "neighbour:", s.cellat(xx - 2, y).bg)
s.kill()
