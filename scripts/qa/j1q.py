import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from j1lib import *
ARGS = ["--project", "j1g", "--config-dir", os.path.join(Q, "cfg1"), "--data-dir", os.path.join(Q, "data1")]
t = T(24, 100, args=ARGS)
t.send("\x10", .3); t.send("workspace", .4)
print("\n".join(l for l in t.sc.lines() if "▸" in l or "Palette" in l or "palette" in l))
print(t.sc.lines()[-1])
t.send("\r", .6); print(t.sc.text())
t.send("\x1b", .3)
# status bar click on the project item
L = t.sc.lines(); print(L[-1]); x = L[-1].find("◆")
print("diamond col", x)
t.click(x + 2, 24, t=.6); print("click ◆ ->", "\n".join(t.sc.lines()[3:10]))
t.kill()
