import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from j1lib import *
t = T(24, 80, args=["--project", "j1a"])
show(t, "start 80x24")
show(t.send("?"), "help in proxy 80x24")
t.send("\x1b")
show(t.send("\x1b[15~"), "F1")
t.kill()
