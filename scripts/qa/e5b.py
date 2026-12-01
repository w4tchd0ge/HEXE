import sys, os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "e5lib.py")).read())
def bgs(s, y, x0, x1): return {s.cellat(x, y).bg for x in range(x0, x1)}
def ats(s, y, x0, x1): return {a for x in range(x0, x1) for a in s.cellat(x, y).at}
s = mk(30, 120)
# tabs: Proxy active at x14-18 row1; Recast ~ x21
base = [style(s, x, 1) for x in range(1, 121)]
move(s, 28, 1); h = [style(s, x, 1) for x in range(1, 121)]
d = [x + 1 for x in range(120) if base[x] != h[x]]
print("hover Recast tab diff cols", d, h[d[0]-1] if d else None, base[d[0]-1] if d else None)
check("tab hover lights", bool(d))
move(s, 15, 1); h2 = [style(s, x, 1) for x in range(1, 121)]
check("active tab unchanged", h2[13:18] == base[13:18], (h2[13:18], base[13:18]))
move(s, 60, 10)  # empty list area
h3 = [style(s, x, 1) for x in range(1, 121)]
check("tab clears on leaving", h3 == base)
# subtabs row 2
b2 = [style(s, x, 2) for x in range(1, 121)]
move(s, 15, 2); h = [style(s, x, 2) for x in range(1, 121)]
print("subtab Intercept hover diff", [x+1 for x in range(120) if b2[x]!=h[x]][:3])
move(s, 40, 2); h = [style(s, x, 2) for x in range(1, 121)]
print("subtab HTTP history (active) diff", [x+1 for x in range(120) if b2[x]!=h[x]][:3])
move(s, 60, 2)
# status bar hints
b3 = [style(s, x, 30) for x in range(1, 121)]
move(s, 60, 30); h = [style(s, x, 30) for x in range(1, 121)]
print("status hint hover diff", [x+1 for x in range(120) if b3[x]!=h[x]][:3], "at 60 =", s.text().splitlines()[29][55:70])
move(s, 20, 30); h = [style(s, x, 30) for x in range(1, 121)]
print("status Intercept off hover diff", [x+1 for x in range(120) if b3[x]!=h[x]][:3])
move(s, 119, 1); h = [style(s, x, 1) for x in range(1, 121)]
print("› hover diff", [x+1 for x in range(120) if base[x]!=h[x]][:3])
move(s, 60, 10)
# non-hover: empty pane, request pane, border
for (x, y) in [(60, 10), (30, 20), (90, 20), (60, 3), (5, 3)]:
    before = [[style(s, xx, yy) for xx in range(1, 121)] for yy in range(1, 31)]
    move(s, x, y)
    after = [[style(s, xx, yy) for xx in range(1, 121)] for yy in range(1, 31)]
    ch = [(xx+1, yy+1) for yy in range(30) for xx in range(120) if before[yy][xx] != after[yy][xx]]
    print("hover at", (x, y), "changed cells:", ch[:6], len(ch))
# ◆ default
x = s.find("◆ default")
print("diamond at", x)
if x:
    b = [style(s, xx, 30) for xx in range(1, 121)]
    move(s, x[0][0]+2, 30); h = [style(s, xx, 30) for xx in range(1, 121)]
    print("◆ hover diff", [xx+1 for xx in range(120) if b[xx]!=h[xx]][:4])
# focus loss
move(s, 28, 1); s.send(b"\x1b[O", .3)
h = [style(s, x, 1) for x in range(1, 121)]
check("focus lost clears", h == base)
s.send(b"\x1b[I", .2)
# resize clears
move(s, 28, 1); s.size(30, 100); s.pump(.5)
h = [style(s, x, 1) for x in range(1, 101)]
print("after resize hover tab cells bg:", {c[2] for c in h[19:30]})
s.kill()
