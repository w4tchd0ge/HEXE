import os, sys, shutil, json, stat
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v5lib.py")).read())
rows, cols = int(sys.argv[1]), int(sys.argv[2])
N = int(sys.argv[3]) if len(sys.argv) > 3 else 6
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
def det(t, a=2, b=None): show(s, t, (a, b or min(rows - 2, 18)))
det("findings F-%d selected" % N)
s.send(b"\t", .4); det("detail focus")
s.send(DOWN, .3); det("down")
s.send(UP * 3, .3); det("up to top")
s.send(b"m", .8); det("after m", 2, rows - 1)
s.send(ESC, .4); det("after esc")
s.send(b"m", .8)
print("alive", s.alive());
s.kill()
