import os, sys, shutil, json
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v5lib.py")).read())
F = QA + "/../files/"
shutil.rmtree(HOME, ignore_errors=True); os.makedirs(HOME)
fresh()
s = mk(30, 100, env=dict(NOTOOLS))
go_findings(s)
do_import(s, F + "hostile.json"); print("import:", status(s))
pal(s, "Export findings"); s.send(DOWN, .2)
def row(t=""):
    L = s.sc.lines(); print(t, [l for l in L if "Findings  " in l][0][14:80], "|", [l for l in L if "Enter exports" in l or "Space" in l or "filter" in l.lower() and "┃" in l][-3][14:90])
row("start")
for i in range(4): s.send(RIGHT, .2); row("right%d" % (i+1))
for i in range(3): s.send(LEFT, .2); row("left%d" % (i+1))
s.send(b" ", .2); row("space")
# mouse: click Selected
p = s.find("Selected F-6"); print(p)
s.click(p[0][0] + 2, p[0][1]); row("click selected")
p = s.find("Filtered"); s.click(p[0][0] + 2, p[0][1]); row("click filtered(unavailable)")
s.send(b"\x1b", .3)
# now set a filter then re-open
s.send(b"\x1b", .2)
print("alive", s.alive())
s.kill()
