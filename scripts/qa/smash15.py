import sys
sys.path.insert(0, "/home/user/HEXE/.claude/worktrees/agent-a22252501133982ef/scripts/qa")
from smash4_lib import *
ed = W + "/target/a6tmp/fakeed.sh"
for label, env, cmd in (("ok", {}, ed), ("missing", {}, "/nonexistent/ed"), ("exit3", {"QA_EXIT": "3"}, ed)):
    h = start(env=env, n=2, cfg='[editors]\nrecast = "%s {file}"\n' % cmd)
    to_recast(h)
    n = len(h.mon)
    h.send(b"\x05", 0.5)
    h.pump(3)
    seq = [m.group(0).decode() for m in re.finditer(rb"\x1b\[(\?(?:1049|1000|2004)[hl]|[<>]\d*u)", h.mon[n:])]
    print(label, seq, "|", h.screen().split("\n")[-1].strip()[:100], "| X-Ed:", any("X-Ed" in l for l in edtext(h)), "| alive", h.alive())
    h.send(K_NEXT, 0.3)
    print("   leaks", leaks(h))
    h.close()
stop()
