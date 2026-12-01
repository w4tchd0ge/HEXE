import os, sys, shutil, json, stat
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v5lib.py")).read())
rows, cols = int(sys.argv[1]), int(sys.argv[2])
F = QA + "/../files/"
shutil.rmtree(HOME, ignore_errors=True); os.makedirs(HOME)
fresh()
s = mk(rows, cols, env=dict(NOTOOLS))
go_findings(s)
do_import(s, F + "hostile.json"); print(status(s))
show(s, "after import", (2, 16))
# select F-4 via click on list row
for y, l in enumerate(s.sc.lines()):
    if " F-4 " in l: s.click(8, y + 1, t=.6); break
show(s, "F-4 selected", (2, rows - 2))
s.send(b"\t", .3); show(s, "tab", (2, 14))
print("alive", s.alive()); s.kill()
