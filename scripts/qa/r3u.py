import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r3lib.py")).read())
s = boot(paths=["/lines.txt", "/hexbin.bin", "/ok.png"], rows=40, cols=120)
sel(s, 0); s.send(ALT_R, 1.0)
e6_at(s, "render text drag 3 rows", "line01", 118, xmin=60, dx0=5, dx1=18, dy=2)
def cp(label, fn, key=CTRL_C):
    n = len(s.raw); fn(); s.send(key, .5); print(label, osc52(s.raw[n:]), "|", s.sc.lines()[-1].strip()[-60:])
m = find_marker(s, "line03", xmin=60)
cp("dbl 'alpha'", lambda: s.dbl(m[0] + 8, m[1]))
cp("dbl 'token_3'", lambda: s.dbl(m[0] + 22, m[1]))
def trip():
    for _ in range(3): s.click(m[0] + 8, m[1], t=.05)
cp("triple", trip)
cp("ctrl+a", lambda: s.send(CTRL_A, .3))
c = osc52(s.raw)[-1]; print("  ctrl+a len", len(c), "lines", c.count(b"\n"), "expected body lines", 59)
# edge drag
n = len(s.raw)
m = find_marker(s, "line05", xmin=60)
os.write(s.fd, b"\x1b[<0;%d;%dM" % (m[0] + 3, m[1])); s.pump(.1)
for i in range(8): os.write(s.fd, b"\x1b[<32;%d;%dM" % (m[0] + 10, 40)); s.pump(.1)
s.pump(.8); os.write(s.fd, b"\x1b[<0;%d;%dm" % (m[0] + 10, 40)); s.pump(.3)
print(pane(s, 23, 40, 60)); s.send(CTRL_C, .5); c = osc52(s.raw[n:]); print("edge-drag clip:", [(x[:20], x[-24:], x.count(b"\n")) for x in c])
# edge drag upward
n = len(s.raw)
os.write(s.fd, b"\x1b[<0;%d;%dM" % (m[0] + 3, 30)); s.pump(.1)
for i in range(8): os.write(s.fd, b"\x1b[<32;%d;%dM" % (m[0] + 10, 23)); s.pump(.1)
s.pump(.8); os.write(s.fd, b"\x1b[<0;%d;%dm" % (m[0] + 10, 23)); s.pump(.3)
print(pane(s, 23, 40, 60)); s.send(CTRL_C, .5); c = osc52(s.raw[n:]); print("edge-drag up clip:", [(x[:20], x[-24:], x.count(b"\n")) for x in c])
s.kill()
