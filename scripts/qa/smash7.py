import sys, stat
sys.path.insert(0, "/home/user/HEXE/.claude/worktrees/agent-a22252501133982ef/scripts/qa")
from smash4_lib import *

ed = W + "/target/a6tmp/fakeed.sh"
open(ed, "w").write("#!/bin/sh\nsleep 0.5\necho 'X-Ed: 1' >> \"$1\"\nexit ${QA_EXIT:-0}\n")
os.chmod(ed, 0o755)


def modes_seq(h, since=0):
    return [m.group(0) for m in re.finditer(rb"\x1b\[(\?(?:1049|1000|1006|2004|1004)[hl]|[<>]\d*u)", h.mon[since:])]


for env, label in (({"EDITOR": ed, "VISUAL": ed}, "ok editor"), ({"EDITOR": "/nonexistent/ed", "VISUAL": "/nonexistent/ed"}, "missing editor"), ({"EDITOR": ed, "VISUAL": ed, "QA_EXIT": "3"}, "exit 3")):
    h = start(env=env)
    to_recast(h)
    n = len(h.mon)
    h.send(b"\x1b[101;5u", 3.0)
    h.pump(1.5)
    print(label, "seq:", [s.decode() for s in modes_seq(h, n)])
    print("  status:", h.screen().split("\n")[-1].strip(), "| editor tail:", [l.strip() for l in edtext(h) if "X-Ed" in l])
    # still responsive + kitty chord still works
    h.send(K_NEXT + K_PREV, 0.5)
    print("  leaks", leaks(h), "alive", h.alive())
    h.close()
stop()
