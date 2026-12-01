import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "R4_lib.py")).read())
# usage: R4_i.py rows cols : link menu (click on link), Go to / Copy, never-followed check, resize reflow
rows, cols = int(sys.argv[1]), int(sys.argv[2])


def rclick(s, x, y):
    s.click(x, y, t=.3)
    s.send(b"\x1b[<2;%d;%dM" % (x, y), .3)
    s.send(b"\x1b[<2;%d;%dm" % (x, y), .6)


s = r4boot(["/login"], rows, cols)
sel(s, 0, t=.6)
s.send(ALT_R, 1.5)
resp(s, "text", lo=14, x0=cols // 2 - 1)
m = find_marker(s, "help[1]", xmin=cols // 2)
print("marker help[1]", m)
if m:
    rclick(s, m[0] + 1, m[1])
    sh(s, "after click on link")
    if not any("Go to link" in l for l in s.sc.lines()):
        s.send(b"\x1b[<2;%d;%dM" % (m[0] + 1, m[1]), .3)
        s.send(b"\x1b[<2;%d;%dm" % (m[0] + 1, m[1]), .6)
        sh(s, "after right click")
    g = find_marker(s, "Copy link")
    print("copy item", g)
    if g:
        n = len(s.raw)
        s.click(g[0] + 2, g[1], t=.6)
        print("clipboard:", osc52(s.raw[n:]), "status:", s.sc.lines()[-1].strip()[:100])
    rclick(s, m[0] + 1, m[1])
    g = find_marker(s, "Go to link")
    print("goto item", g)
    if g:
        s.click(g[0] + 2, g[1], t=.6)
        resp(s, "after go to", lo=14, x0=cols // 2 - 1)
# the js and never links
for name in ("js[2]", "never[3]"):
    m = find_marker(s, name, xmin=cols // 2)
    print(name, m)
    if m:
        rclick(s, m[0] + 1, m[1])
        g = find_marker(s, "Copy link")
        if g:
            n = len(s.raw)
            s.click(g[0] + 2, g[1], t=.6)
            print(name, "clipboard:", osc52(s.raw[n:]))
        else:
            sh(s, "no menu for " + name)
# resize
t0 = time.time()
s.size(rows + 8, cols + 30)
for i in range(40):
    s.pump(.05)
resp(s, "after resize", lo=14, x0=(cols + 30) // 2)
log = open(LOG).read() if os.path.exists(LOG) else ""
print("origin log:", log.split())
print("leaks", leaks(s.raw), "alive", s.alive())
s.kill()
