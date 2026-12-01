import sys
sys.path.insert(0, "/home/user/HEXE/.claude/worktrees/agent-a22252501133982ef/scripts/qa")
from smash4_lib import *
for n in (160_000, 320_000):
    h = start(n=0)
    t0 = time.time()
    ok = h.blast(b"\x1b]" + b"z" * n, deadline=150)
    t1 = time.time() - t0
    print("OSC %d: %.1fs complete=%s" % (n, t1, ok), flush=True)
    h.close()
stop()
