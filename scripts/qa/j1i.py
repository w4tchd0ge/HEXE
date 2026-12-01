import sys, os, subprocess
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from j1lib import *
CFG = sys.argv[1] if len(sys.argv) > 1 else "cfg2"
ARGS = ["--project", "j1g", "--config-dir", os.path.join(Q, CFG), "--data-dir", os.path.join(Q, "data1")]
t = T(40, 120, args=ARGS)
last = lambda: t.sc.lines()[-1]
t.send("\x1b2", .4)
print("toast/status at start:", last())
t.send("?", .4)
txt = t.sc.text()
for k in ("Comment on history", "Sort history by next", "Quit hexe"):
    print([l.strip() for l in t.sc.lines() if k in l])
t.send("\x1b", .3)
# history: s must do nothing, ctrl+k must open comment
before = t.sc.text()
t.send("s", .3); print("s changed screen:", t.sc.text() != before)
t.send("j", .3)
t.send("\x0b", .4); print("ctrl+k ->", last()); print("\n".join(l for l in t.sc.lines() if "omment" in l)[:300])
t.send("\x1b", .3)
t.send("c", .4); print("c ->", last())
t.send("\x1b", .3)
# recast
t.send("\x1b3", .4)
t.send("\x1bOP", .4)
for k in ("Cast request", "New Recast tab", "Rename Recast tab", "Close Recast tab"):
    print([l.strip() for l in t.sc.lines() if k in l])
t.send("\x1b", .3)
print(t.sc.lines()[1][:100])
t.send("\x0e", .3); print("ctrl+n ->", t.sc.lines()[1][:100])
t.send("\x1bn", .3); print("alt+n ->", t.sc.lines()[1][:100])
t.send("\x1b[17~", .3); print("f6 ->", last(), "|", t.sc.lines()[-2][:100])
t.send("\x1bOQ", .3); print("f2 ->", last())
t.kill()
