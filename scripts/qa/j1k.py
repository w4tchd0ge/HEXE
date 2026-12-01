import sys, os, subprocess
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from j1lib import *
ARGS = ["--project", "j1g", "--config-dir", os.path.join(Q, "cfg1"), "--data-dir", os.path.join(Q, "data1")]
t = T(40, 120, args=ARGS)
L = lambda: t.sc.lines()
def mid(): return " / ".join(l.strip("│┃ ").strip()[:70] for l in L()[14:26] if "┃" in l and l.count("┃") >= 2 and l.strip("│┃ ")[:1] != "")
t.send("\x1b2", .4)
t.send("j", .3)
t.send("\x1b[3~", .4); print("Del ->", [l[40:100] for l in L() if "elete" in l or "Cancel" in l][:4])
t.send("\x1b", .3)
t.send("\x1bR", .4); print("alt+shift+r ->", L()[-1].strip()[:60]); print(L()[1][:100])
t.send("\x0e", .4); print("ctrl+n ->", L()[1][:100])
t.send("\x1bw", .4); print("alt+w ->", L()[1][:100], "|", [l[30:100] for l in L() if "Close" in l or "unsent" in l][:3])
t.send("\x1bT", .4); print("alt+shift+t ->", L()[1][:100])
t.send("\x0c", .4); print("ctrl+l ->", L()[-1].strip()[:90]); t.send("\x1b", .3)
t.send("\x1bOQ", .4); print("F2 ->", L()[-1].strip()[:90]); print([l[30:100] for l in L() if "ename" in l][:3]); t.send("\x1b", .3)
t.send("\x1b.", .3); print("alt+. next recast tab? status", L()[-1].strip()[:60])
t.kill()
