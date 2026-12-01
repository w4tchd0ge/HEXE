import sys, os, subprocess
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from j1lib import *
ARGS = ["--project", "j1g", "--config-dir", os.path.join(Q, "cfg1"), "--data-dir", os.path.join(Q, "data1")]
def check(t, label):
    L = t.sc.lines()
    for i, l in enumerate(L):
        if "┗" in l or ("┏" in l and "━" in l):
            others = [c for c in l if c in "└┘┌┐├┤┬┴"]
            if others:
                print("  BORDER-CLASH", label, "row", i, repr(l[:140]))
for (R, C) in [(16, 60), (24, 80), (30, 100), (40, 120), (60, 200), (45, 130)]:
    t = T(R, C, args=ARGS)
    for tool in "2345789":
        t.send("\x1b" + tool, .3)
        for sel in range(2):
            if sel: t.send("j", .2)
            for key, name in (("?", "help"), ("\x10", "palette")):
                if tool in "3": key = "\x1bOP" if key == "?" else key
                t.send(key, .3)
                check(t, f"{R}x{C} tool{tool} sel{sel} {name}")
                t.send("\x1b", .2)
    t.kill()
print("done")
