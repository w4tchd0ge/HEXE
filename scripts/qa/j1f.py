import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from j1lib import *
for (R, C) in [(16, 60), (24, 80), (40, 120), (60, 200)]:
    t = T(R, C, args=["--project", "j1b"])
    t.send("\x1b2", .4)
    s = t.send("\x10", .5)
    print("#### palette", R, C)
    if R == 24 or R == 60:
        print(s)
    else:
        print("\n".join(t.sc.lines()[:7])); print(t.sc.lines()[-1])
    t.send("rep", .4)
    print("---- rep"); print("\n".join(t.sc.lines()[:12] if R != 24 else t.sc.lines()))
    t.kill()
