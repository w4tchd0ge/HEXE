import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from j1lib import *
ARGS = ["--project", "j1g", "--config-dir", os.path.join(Q, "cfg1"), "--data-dir", os.path.join(Q, "data1")]
t = T(30, 100, args=ARGS)
L = lambda: t.sc.lines()
t.send("\x1b2", .4)
for key, nm in (("?", "help"), ("\x10", "palette")):
    t.send(key, .4)
    t.click(40, 1, t=.5)   # tab bar: Ritual?
    print(nm, "click tab bar ->", L()[-1].strip()[:40], "| open:", "Keyboard shortcuts" in t.sc.text() or "Command palette" in t.sc.text())
    t.send("\x1b2", .3)
    t.send(key, .4)
    t.click(3, 12, t=.5)
    print(nm, "click on history row outside box ->", [l[:30] for l in L()[8:16] if "▸" in l])
    t.send("\x1b", .2)
t.kill()
