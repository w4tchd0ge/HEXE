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
def menu(y, t, x=150):
    s.click(x, y, b=2, t=.6)
    L = s.sc.lines()
    print("==", t, "|", status(s).strip()[-50:])
    for l in L:
        if "┃" in l and any(k in l for k in ("Merge", "suggest", "Dismiss", "Don't", "Export", "Import", "Edit", "Copy", "Delete", "Add", "Remove")):
            i = l.rindex("┃", 0, len(l) - 1) if False else l.index("┃", 105) if "┃" in l[105:] else 0
            print("   ", l[100:].strip())
    s.send(ESC, .3)
menu(3, "hint row")
menu(6, "+n more")
menu(7, "title row")
# hover tests
def hv(pat, nth=0):
    p = s.find(pat)
    if not p: print("no", pat); return
    x, y = p[nth]; b = style(s, x + 1, y); move(s, x + 1, y); a = style(s, x + 1, y); print("hover", pat, b[1:], "->", a[1:])
hv("merge"); hv("dismiss"); hv("F-5 ")
move(s, 1, 1)
hv("Tags"); hv("Status      ")
# keyboard (fresh focus)
s.click(10, 5, t=.4); s.send(b"\t", .3); print("focus:", status(s).strip()[-70:])
s.send(DOWN * 3, .3); print("on +n:", status(s).strip()[-70:]); s.send(b"m", .6); print("m on +n more:", status(s).strip()[-60:])
s.send(DOWN, .3); print("on title:", status(s).strip()[-70:]); s.send(b"m", .6); print("m on title:", status(s).strip()[-60:])
s.send(b"\x1b[3~", .5); print("Del on title row:", status(s).strip()[-70:], "|", s.text().count("Delete"))
print("alive", s.alive()); s.kill()
