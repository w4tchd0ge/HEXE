import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from j1lib import *
ARGS = ["--project", "j1g", "--config-dir", os.path.join(Q, "cfg1"), "--data-dir", os.path.join(Q, "data1")]
def run(label, steps):
    t = T(24, 80, args=ARGS)
    t.send("\x1b2", .4)
    print(label, end=": ")
    for s in steps:
        if s[0] == "k": t.send(s[1], .4)
        else: t.click(s[1], s[2], t=.4)
        print(t.sc.lines()[-1].strip().split("│")[0].strip(), end=" ; ")
    print()
    t.kill()
run("A help, click tabbar", [("k", "?"), ("c", 40, 1)])
run("B help, click bottom border, ?, click tabbar", [("k", "?"), ("c", 40, 23), ("k", "?"), ("c", 40, 1)])
run("C help, click bottom border", [("k", "?"), ("c", 40, 23)])
run("D help, click status bar", [("k", "?"), ("c", 40, 24)])
