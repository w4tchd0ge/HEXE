import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from j1lib import *
R, C, tool = int(sys.argv[1]), int(sys.argv[2]), sys.argv[3]
t = T(R, C, args=["--project", "j1b"])
t.send("\x1b" + tool, .5)
for _ in range(int(sys.argv[4]) if len(sys.argv) > 4 else 0): t.send("\t", .3)
show(t.sc.lines()[-1], "status before")
show(t.send("\x1bOP", .5), "F1")
t.kill()
