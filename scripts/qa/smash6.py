import sys
sys.path.insert(0, "/home/user/HEXE/.claude/worktrees/agent-a22252501133982ef/scripts/qa")
from smash4_lib import *

# Late kitty reply: terminal answers the \e[?u query after `delay` seconds.
for delay in (0.3, 0.9, 1.3, 2.5, 6.0):
    server()
    h = H.__new__(H)
    h.rows, h.cols = 40, 120
    h.t = T(rows=40, cols=120)
    h.scr = Screen(40, 120); h.mon = b""
    h.ans = lambda t, o: None
    h.pump(delay)
    h.send(b"\x1b[?0u\x1b[?62;c", 0.5)   # the (late) reply
    h.pump(2.5)
    st, kb = h.modes()
    print("reply after %.1fs: kitty pushes=%s  alive=%s" % (delay, kb, h.alive()))
    if kb:
        pass
    # does Ctrl+Shift+, (CSI-u) still work / leak? Esc, then type csi-u in a text field: use '/' filter
    h.send(b"/", 0.3)
    h.send(K_PREV + K_NEXT + L_PREV, 0.4)
    print("   filter line:", [l.strip() for l in h.screen().split("\n") if "filter" in l or "<" in l][:2])
    h.close()
stop()
