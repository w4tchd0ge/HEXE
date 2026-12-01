import sys
sys.path.insert(0, "/home/user/HEXE/.claude/worktrees/agent-a22252501133982ef/scripts/qa")
from smash_lib import *
h = H()
print(h.screen())
print(h.modes())
h.send(b"\x12", 0.6)  # ctrl+r
print(h.screen())
h.close()
