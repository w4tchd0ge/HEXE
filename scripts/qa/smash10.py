import sys, random
sys.path.insert(0, "/home/user/HEXE/.claude/worktrees/agent-a22252501133982ef/scripts/qa")
from smash4_lib import *

# unterminated OSC / DCS / APC / CSI scaling: time until hexe has consumed N bytes and answers F1
for intro, nm in ((b"\x1b]", "OSC"), (b"\x1bP", "DCS"), (b"\x1b_", "APC"), (b"\x1b[", "CSI-params"), (b"\x1b[200~", "paste-start")):
    for n in (10_000, 20_000, 40_000, 80_000):
        h = start(n=0)
        body = (b"z" if nm != "CSI-params" else b"1;")
        t0 = time.time()
        ok = h.blast(intro + body * (n // len(body)), deadline=100)
        t1 = time.time() - t0
        h.pump(0.3)
        print("%-12s %7d bytes: consumed in %5.1fs (complete=%s) alive=%s" % (nm, n, t1, ok, h.alive()), flush=True)
        h.close()
        if t1 > 30:
            break
# what ends it: does the swallowed state recover?
h = start(n=0)
h.blast(b"\x1b]" + b"z" * 30000)
print("after OSC, send BEL+F1:", end=" ")
h.blast(b"\x07")
before = h.screen(); h.t.send(b"\x1bOP", 0, h._on); h.pump(1.0)
print("changed" if h.screen() != before else "NO CHANGE (still swallowing)")
h.close()
stop()
