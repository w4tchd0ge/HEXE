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
def notices(t=""):
    L = s.sc.lines()
    out = []
    for y, l in enumerate(L):
        if "Notice" in l or "Evidence    " in l or l.strip().startswith("│ Evidence"):
            i = l.index("Notice") if "Notice" in l else l.index("Evidence")
            # selected-row marker: bg of the cell at i+2
            c = s.cellat(i + 3, y + 1)
            out.append((l[i:i + 62].rstrip(), c.bg, tuple(c.at)))
    print("--", t, "|", status(s).strip()[-60:])
    for o in out: print("   ", o)
def count():
    return [l for l in s.sc.lines() if "Findings ·" in l][0][:30]
s.send(b"\t", .4); notices("detail focus")
s.send(b"m", .7); notices("m dialog open")
print(" ".join(l.strip()[:90] for l in s.sc.lines() if "Delete F" in l or "Only evidence" in l or "Its evidence" in l))
s.send(b"\r", .5); notices("Enter on default (Cancel?)"); print(count())
s.send(b"m", .7); print("2nd merge:", status(s).strip()[-60:]); s.send(b"\r", .5)
s.send(b"m", .7); s.send(b"y", .8); notices("after y"); print(count())
# now F-5 selected? print list
show(s, "list", (2, 14))
s.kill()
