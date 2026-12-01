import sys
sys.path.insert(0, "/home/user/HEXE/.claude/worktrees/agent-a22252501133982ef/scripts/qa")
from smash_env import *

h = start()
to_recast(h)
for i in range(4):
    h.send(b"\x1b[15~", 0.8)   # F5 cast
    h.send(b"\x1b[B" * 5 + b"X-T%d: 1" % i, 0.3)
h.send(b"\x1b[15~", 0.8)
print(req_pane(h)[:2500])
for nm, p in (("K_PREV", K_PREV), ("K_PREV", K_PREV), ("K_NEXT", K_NEXT), ("K_PREV2", K_PREV2), ("A_PREV", A_PREV), ("L_PREV", L_PREV), ("L_NEXT", L_NEXT)):
    h.send(p, 0.5)
    r = req_pane(h)
    print(nm, "->", [l.strip() for l in r.split("\n") if "X-T" in l or "<" in l or ">" in l][:4])
h.close(); stop()
