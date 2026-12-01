import os, sys, shutil, json, stat
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v5lib.py")).read())
rows, cols = int(sys.argv[1]), int(sys.argv[2])
shutil.rmtree(HOME, ignore_errors=True); os.makedirs(HOME)
fresh()
s = mk(rows, cols, env=dict(NOTOOLS))
op, log = vorigin(); s.op = op
for i in range(4):
    curl(s, "http://127.0.0.1:%d/search/items?q=%d" % (op, i))
curl(s, "http://127.0.0.1:%d/totally/different/thing" % op)
s.send(b"\x1bp", .5)
show(s, "history", (2, 14))
for i in range(4):
    s.click(30, 6 + i); os.write(s.fd, ALT_F); s.pump(.7)
go_findings(s)
show(s, "findings", (2, rows - 2))
print("alive", s.alive()); s.kill()
