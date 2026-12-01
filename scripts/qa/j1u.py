import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from j1lib import *
ARGS = ["--project", "j1g", "--config-dir", os.path.join(Q, "cfg1"), "--data-dir", os.path.join(Q, "data1")]
t = T(24, 100, args=ARGS)
t.send("\x1b2", .4); t.send("?", .4)
for q in ("kitty", "(kitty", "Mouse", "terminal", "elsewhere", "↳"):
    t.send("\x7f" * 20, .1); t.send(q, .4)
    print("=====", q); print("\n".join(l[:100] for l in t.sc.lines()[2:14]))
t.kill()
