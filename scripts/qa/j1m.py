import sys, os, subprocess
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from j1lib import *
ARGS = ["--project", "j1g", "--config-dir", os.path.join(Q, "cfg1"), "--data-dir", os.path.join(Q, "data1")]
env = {}
for a in sys.argv[2:]:
    k, v = a.split("=", 1); env[k] = v
t = T(60, 100, args=ARGS, env=env)
t.send("\x1b" + sys.argv[1], .4)
t.send("\x1bOP", .5)
pages = []
for i in range(12):
    L = t.sc.lines()
    pages.append(L)
    if "↓" not in L[-3] and "↓" not in L[-2]: break
    t.send("\x1b[6~", .3)
seen = set()
for L in pages:
    for l in L[1:-2]:
        l = l.strip("┃ ").rstrip("┃ ").rstrip()
        if l and l not in seen:
            seen.add(l); print(l)
t.kill()
