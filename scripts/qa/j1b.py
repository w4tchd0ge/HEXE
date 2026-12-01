import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from j1lib import *
R, C = int(sys.argv[1]), int(sys.argv[2])
ARGS = ["--project", "j1g", "--config-dir", os.path.join(Q, "cfg1"), "--data-dir", os.path.join(Q, "data1")]
t = T(R, C, args=ARGS)
for tool in range(1, 10):
    t.send("\x1b" + str(tool), .5)
    for pane in range(4):
        status = t.sc.lines()[-1].strip().split("│")[0].strip()
        h = t.send("\x1bOP", .4).split("\n")
        here = [l.strip("┃ ") for l in h if "Here:" in l]
        groups = [l.strip("┃ ") for l in h[2:] if l.startswith("┃ ") and l[2:3] not in " " and "Here" not in l and "Project" not in l and "Type to" not in l and "·····" not in l and "↳" not in l and l.strip("┃ ")]
        print(f"t{tool} p{pane} [{status}] {here} groups: {groups[:3]}")
        t.send("\x1b", .3)
        t.send("\t", .3)
t.kill()
