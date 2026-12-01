import os, sys, shutil, json, stat
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v5lib.py")).read())
F = QA + "/../files/"
shutil.rmtree(HOME, ignore_errors=True); os.makedirs(HOME)
fresh()
s = mk(30, 110, env=dict(NOTOOLS))
go_findings(s)
do_import(s, F + "hostile.json")
p = s.find(r"\bmed\b")[0]; s.click(p[0] + 1, p[1], t=.5)
show(s, "filter med", (2, 12))
pal(s, "Export findings"); show(s, "export w/ filter", (9, 22))
s.send(DOWN * 2, .2)
# all statuses off via keyboard
s.send(b" ", .1)
for i in range(4): s.send(RIGHT, .1); s.send(b" ", .1)
show(s, "all off", (9, 22))
s.send(b"\r", 1.0); show(s, "enter with no statuses", (9, 22)); print(status(s).strip()[-80:])
s.send(DOWN * 4, .2); s.send(b"~/f.json", .2)
s.send(UP * 5, .2); s.send(RIGHT, .1)  # format row now?
print("alive", s.alive()); s.kill()
