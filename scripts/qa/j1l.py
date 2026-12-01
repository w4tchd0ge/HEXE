import sys, os, subprocess
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from j1lib import *
ARGS = ["--project", "j1g", "--config-dir", os.path.join(Q, "cfg1"), "--data-dir", os.path.join(Q, "data1")]
t = T(40, 120, args=ARGS)
L = lambda: t.sc.lines()
t.send("\x1b3", .4)
print(L()[1][:100]); print(L()[-1])
t.click(5, 2); print("clicked tab1:", L()[-1].strip()[:50]); print("\n".join(L()[1:5]))
for k, n in (("\x1b.", "alt+."), ("\x1b.", "alt+."), ("\x1b,", "alt+,"), ("\x1b[1;3C", "alt+right"), ("\x1b[1;3D", "alt+left")):
    t.send(k, .4); print(n, "->", L()[-1].strip()[:30], "|", L()[2][:80])
t.kill()
