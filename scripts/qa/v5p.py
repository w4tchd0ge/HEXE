import os, sys, shutil, json, stat
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v5lib.py")).read())
rows, cols = int(sys.argv[1]), int(sys.argv[2])
N = 7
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
def notices(t=""):
    L = s.sc.lines(); out = []
    for y, l in enumerate(L):
        if "Notice" in l:
            i = l.index("Notice"); c = s.cellat(i + 3, y + 1)
            out.append((l[i:i + 50].rstrip(), c.bg))
    print("--", t, "|", status(s).strip()[-50:])
    for o in out: print("   ", o)
s.send(b"\t", .4); notices("start (F-%d)" % N)
s.send(b"\x1b[3~", .6); notices("Del on first")
s.send(DOWN * 3, .3); notices("down3")
s.send(b"\x1b[3~", .6); notices("Del on '+ n more' or whatever")
# palette dismiss away from hint row
s.send(DOWN * 2, .3); notices("down2 (title row?)")
pal(s, "Dismiss notice or duplicate hint"); notices("palette dismiss off-row")
pal(s, "Dismiss"); show(s, "pal dismiss 2", (2, 8))
s.send(UP * 8, .3); notices("up")
pal(s, "Dismiss notice or dup"); notices("palette dismiss ON hint row")
# switch to another finding and back
s.click(8, 7 + 1); s.pump(.5); notices("clicked other list row")
s.kill()
