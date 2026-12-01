import sys, os, subprocess
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from j1lib import *
ARGS = ["--project", "j1g", "--config-dir", os.path.join(Q, "cfg1"), "--data-dir", os.path.join(Q, "data1")]
def traffic(n=5):
    for i in range(n):
        subprocess.run(["curl", "-s", "-x", "http://127.0.0.1:18771", "http://127.0.0.1:18772/index.html?i=%d" % i, "-o", "/dev/null"], timeout=10)
for (R, C) in [(40, 120), (24, 100), (24, 80), (30, 140)]:
    t = T(R, C, args=ARGS)
    t.send("\x1b2", .4)
    traffic()
    t.pump(.8)
    print("##### status", R, C)
    print(t.sc.lines()[-1])
    t.send("j", .3); print(t.sc.lines()[-1])
    t.send("\r", .3); print(t.sc.lines()[-1])
    t.send("\t", .3); print(t.sc.lines()[-1])
    t.send("\t", .3); print(t.sc.lines()[-1])
    t.send("\x1b3", .3); print(t.sc.lines()[-1], "|", t.sc.lines()[0][-30:])
    t.send("\x1b7", .3); print(t.sc.lines()[-1])
    if (R, C) == (40, 120):
        t.send("\x1b2", .3)
        t.send("?", .3); print(t.sc.lines()[-1]); print("\n".join(t.sc.lines()[:8])); print("\n".join(t.sc.lines()[-5:]))
    t.kill()
