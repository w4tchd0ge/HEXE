import os, sys, shutil, json, stat
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v5lib.py")).read())
rows, cols = int(sys.argv[1]), int(sys.argv[2])
N = 5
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
            i = l.index("Notice"); out.append(l[i + 12:i + 50].rstrip())
    print("--", t, "|", status(s).strip()[-50:], "|", out)
s.send(b"\t", .4); notices("F-5 start")
s.send(b"\x10", .4); s.send(b"Dismiss", .5); show(s, "palette", (2, 12)); s.send(b"\r", .6); notices("palette dismiss on hint row")
s.send(DOWN, .2); s.send(b"\x1b[3~", .6); notices("Del second")
# check list menu has export etc, detail menu text on hint row
s.send(UP * 4, .3); s.send(b"\x1bm" if False else b"\x1b[29~", .5)
s.send(ESC, .3)
# go to F-4 and check pair F-4/F-5 not suggested
s.click(8, 7); s.pump(.5); notices("clicked row 7")
os.kill(s.pid, 9); s.pump(.3)
s2 = mk(rows, cols, env=dict(NOTOOLS)); s = s2
go_findings(s)
for sel in (7, 8, 9):
    s.click(8, sel); s.pump(.4); s.send(b"\t", .3); s.send(b"\r", .4); s.send(b"!", .2); s.send(b"\r", 1.2)
    sl = [l for l in s.sc.lines() if "Detail ·" in l][0]; print(sl[sl.index("Detail"):sl.index("Detail") + 14]); notices("after retitle row %d" % sel)
    s.send(b"\x1b", .3)
    show(s, "", (2, 8))
print("alive", s.alive()); s.kill()
