import sys, os, re
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from j1lib import *
t = T(24, 80, args=["--project", "j1b"])
t.send("\x1b2", .4)
t.raw = b""
t.send("?", .6)
print(repr(t.raw.decode("utf8", "replace")[-3000:]))
t.kill()
