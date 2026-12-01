import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r2lib.py")).read())
s = boot(rows=40, cols=200, paths=("/html",))
last = lambda: s.sc.lines()[-1]
base = open(cfgpath()).read()
open(cfgpath(), "w").write(base + '\n[render]\nno_sandbox = true\njavascript = true\n'); s.pump(2.5); print("W200:", last())
open(cfgpath(), "w").write(base + '\n[render.renderer]\nhtml = "bogus"\n'); s.pump(2.5); print("W200 bogus:", last())
# Settings tab
p = s.find(r"Settings")
print(p)
if p: s.click(p[0][0]+1, p[0][1], t=.8); sh(s, "settings", (1, 40))
