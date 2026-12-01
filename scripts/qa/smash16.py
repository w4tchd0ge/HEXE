import sys
sys.path.insert(0, "/home/user/HEXE/.claude/worktrees/agent-a22252501133982ef/scripts/qa")
from smash4_lib import *
for tab in ("proxy", "recast"):
    for intro, nm in ((b"\x1b]", "OSC"), (b"A", "plain 'A'x")):
        h = start(n=2)
        if tab == "recast":
            to_recast(h)
        t0 = time.time()
        h.blast(intro + b"z" * 60000, deadline=120)
        print("%-7s %-10s 60KB consumed in %.1fs" % (tab, nm, time.time() - t0), flush=True)
        h.close()
# status hint when kitty is unavailable
h = start(n=2, kbd=False)
to_recast(h)
print("no-kitty status bar:", h.screen().split("\n")[-1].strip()[:110])
h.close()
stop()
