import os, sys, shutil, json, stat
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v5lib.py")).read())
rows, cols = int(sys.argv[1]), int(sys.argv[2])
N = 6
shutil.rmtree(HOME, ignore_errors=True); os.makedirs(HOME)
fresh()
s = mk(rows, cols, env=dict(NOTOOLS))
op, log = vorigin(); s.op = op
for i in range(N):
    curl(s, "http://127.0.0.1:%d/search/items?q=%d" % (op, i))
s.send(b"\x1bp", .5)
for i in range(N):
    s.click(30, 6 + i); os.write(s.fd, ALT_F); s.pump(.7)
go_findings(s)
def nrows(t=""):
    out = []
    for y, l in enumerate(s.sc.lines()):
        if "Notice" in l:
            i = l.index("Notice"); out.append((y + 1, l[i + 12:].rstrip().strip("│┃ ")))
    print("--", t, "|", status(s).strip()[-60:]); [print("   ", o) for o in out]
    return out
o = nrows("start")
y = o[0][0]
line = s.sc.lines()[y - 1]
print(repr(line))
mi = s.find("merge"); di = s.find("dismiss"); print("merge", mi, "dismiss", di)
# hover over merge link
if mi:
    x, yy = mi[0]; b = style(s, x + 1, yy); move(s, x + 1, yy); a = style(s, x + 1, yy); print("hover merge", b, a)
    if di:
        x2, y2 = di[0]; move(s, x2 + 1, y2); print("hover dismiss", style(s, x2 + 1, y2))
# click F-5 link
i5 = s.find(r"F-5 ")
print("F-5 links", i5)
# click dismiss link
if di:
    s.click(di[0][0] + 2, di[0][1], t=.6); nrows("after dismiss click")
if s.find("merge"):
    mi = s.find("merge")[0]; s.click(mi[0] + 2, mi[1], t=.8); nrows("after merge click"); show(s, "merge dlg", (6, 24))
    # click Cancel
    p = s.find(r"\[ Cancel \]");
    if p: s.click(p[-1][0] + 3, p[-1][1], t=.5)
    show(s, "after cancel", (3, 8))
# right click on notice row -> menu
o = nrows("again");
if o:
    s.click(60, o[0][0], b=2, t=.6); show(s, "ctx menu on hint row", (2, rows - 3))
    s.send(ESC, .3)
# right click on + n more
mo = [r for r in o if "more" in r[1]]
if mo:
    s.click(60, mo[0][0], b=2, t=.6); show(s, "ctx menu on +n more", (2, rows - 3)); s.send(ESC, .3)
# right-click on title row
s.click(60, o[-1][0] + 1, b=2, t=.6); show(s, "ctx menu on title row", (2, rows - 3)); s.send(ESC, .3)
print("alive", s.alive()); s.kill()
