import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from j1lib import *
ARGS = ["--project", "j1g", "--config-dir", os.path.join(Q, "cfg1"), "--data-dir", os.path.join(Q, "data1")]
for (R, C) in [(8, 20), (12, 50), (15, 59), (16, 60), (6, 30), (3, 10), (1, 1)]:
    t = T(R, C, args=ARGS)
    print("#####", R, C, "alive", t.alive())
    t.send("\x1b2", .3)
    for key, nm in (("?", "help"), ("\x10", "palette")):
        t.send(key, .5)
        print("--", nm); print(t.sc.text())
        t.send("send", .3)
        t.send("\x1b[6~\x1b[F\x1b[H", .3)
        t.send("\x1b", .2); t.send("\x1b", .2)
    t.send("?", .3)
    t.size(40, 120); t.pump(.5); print("-- resized big w/ help open: ", L := t.sc.lines()[-1].strip()[:60])
    t.size(R, C); t.pump(.5)
    t.size(30, 90); t.pump(.5)
    print("alive after resizes", t.alive(), "help open:", "Keyboard shortcuts" in t.sc.text())
    t.kill()
