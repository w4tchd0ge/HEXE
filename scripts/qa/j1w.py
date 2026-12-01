import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from j1lib import *
ARGS = ["--project", "j1g", "--config-dir", os.path.join(Q, "cfg1"), "--data-dir", os.path.join(Q, "data1")]
t = T(24, 80, args=ARGS)
L = lambda: t.sc.lines()
t.send("\x1b2", .4)
t.send("?", .4); t.send("send", .3); t.send("\x10", .5)
print("help->ctrl+p:", L()[-1].strip()[:70]); print("query:", [l.strip("│┃ ")[:40] for l in L() if "›" in l])
t.send("\x1b", .3)
t.send("\x1b3", .4)
t.send("\x10", .5); print("\n".join(l[:80] for l in L()[3:22]))
t.send("keyboard", .4); print([l.strip("│┃ ")[:70] for l in L() if "▸" in l and "Command" not in l])
t.send("\r", .5); print("palette->show shortcuts opens help:", "Keyboard shortcuts" in t.sc.text(), [l.strip("┃ ")[:50] for l in L() if "Here:" in l])
t.send("\x1b", .3)
t.send("\x10", .4); t.send("quit", .3); print("quit row:", [l.strip("│┃ ")[:70] for l in L() if "▸" in l and "Command" not in l])
t.kill()
