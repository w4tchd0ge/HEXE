import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "R4_lib.py")).read())
# usage: R4_j.py [rows cols] : 80x24 link actions on all three links, via mouse right-click and Alt+M
rows, cols = (int(sys.argv[1]), int(sys.argv[2])) if len(sys.argv) > 2 else (24, 80)
s = r4boot(["/login"], rows, cols)
x0 = cols // 2 + 1


def rclick(x, y):
    s.click(x, y, t=.3)
    s.send(b"\x1b[<2;%d;%dM" % (x, y), .3)
    s.send(b"\x1b[<2;%d;%dm" % (x, y), .6)


sel(s, 0, t=.6)
s.send(ALT_R, 1.5)
s.click(x0 + 3, rows - 4, t=.4)
for tag in ("help[1]", "js[2]", "never[3]", "[1]: ", "[2]: ", "[3]: "):
    # scroll to top then down until the marker is visible
    s.send(b"\x1b[H", .3)
    found = None
    for i in range(12):
        found = find_marker(s, tag, xmin=cols // 2)
        if found: break
        s.wheel(x0 + 3, rows - 4, up=False, n=1)
        s.pump(.2)
    print(tag, "found", found)
    if not found: continue
    for act in ("Copy link", "Go to link"):
        rclick(found[0] + 1, found[1])
        g = find_marker(s, act)
        if not g:
            sh(s, "no menu " + tag)
            s.send(b"\x1b", .3)
            continue
        n = len(s.raw)
        s.click(g[0] + 2, g[1], t=.6)
        print("  ", tag, act, "clipboard:", osc52(s.raw[n:]), "| status:", s.sc.lines()[-1].strip()[-50:])
        if act == "Go to link": resp(s, "after go to " + tag, lo=15, x0=x0 - 1)
# keyboard route: Alt+M on caret
s.send(b"\x1bm", .6)
sh(s, "alt+m", rows=(10, rows))
s.send(b"\x1b", .3)
print("origin log:", open(LOG).read().split())
print("leaks", leaks(s.raw), "alive", s.alive())
s.kill()
