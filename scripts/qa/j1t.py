import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from j1lib import *
ARGS = ["--project", "j1g", "--config-dir", os.path.join(Q, "cfg1"), "--data-dir", os.path.join(Q, "data1")]
t = T(30, 110, args=ARGS)
L = lambda: t.sc.lines()
isopen = lambda: "Keyboard shortcuts" in t.sc.text()
t.send("\x1b2", .4)
t.send("/", .3); t.send("?", .3); print("in filter field '?' -> help open:", isopen(), "|", [l for l in L() if "Filter" in l or "filter" in l][:2])
t.send("\x1bOP", .4); print("F1 in filter field -> open:", isopen(), [l.strip("┃ ") for l in L() if "Here:" in l])
t.send("\x1b", .3); print("esc closes help, filter field still?", L()[-1].strip()[:60])
t.send("\x1b", .3)
# help filter semantics
t.send("?", .4)
for q in ("alt+shift", "SEND F5", "  send  ", "ctrl+", "+", "kitty", "[", "\\", ".*", "%s%n"):
    t.send("\x15" if False else "", 0)
    t.send("\x1b[3;5~" if False else "", 0)
    # clear
    t.send("\x7f" * 40, .1)
    t.send(q, .3)
    rows = [l for l in L() if "·····" in l or "No keys" in l]
    print(repr(q), "->", len(rows), "rows;", (rows[0].strip("┃ ")[:70] if rows else ""))
# ctrl+backspace
t.send("\x08", .3); print("ctrl+bs (0x08) filter now:", L()[2].strip("┃ ")[:40])
t.send("\x1b[127;5u", .3); print("kitty ctrl+bs:", L()[2].strip("┃ ")[:40])
# very long filter
t.send("a" * 5000, .6); print("5000 chars:", L()[2][:60], t.alive())
t.send("\x7f" * 5100, .8); print("cleared:", L()[2][:60])
# arrow keys in filter move scroll
t.send("\x1b[B\x1b[B\x1b[B", .3); print("down x3 first body row:", L()[7].strip("┃ ")[:60])
t.send("\x1b[A", .3); print("up:", L()[7].strip("┃ ")[:60])
t.send("\x1b[F", .3); print("End:", [l for l in L() if "above" in l or "more" in l][-1][:60])
t.send("\x1b[H", .3); print("Home:", [l for l in L() if "above" in l or "more" in l][-1][:60])
t.send("\x1b[5~", .3); print("PgUp at top:", [l for l in L() if "above" in l or "more" in l][-1][:60])
t.send("?", .3); print("'?' typed in filter (help still open):", isopen(), L()[2].strip("┃ ")[:30])
t.send("\x7f", .2); t.send("?", .3)
t.send("\x1b", .3); print("closed:", not isopen())
t.send("?", .3); t.send("\x1bOP", .3); print("F1 closes:", not isopen())
t.send("?", .3); t.send("?", .3); print("'?' second toggles? open:", isopen())
t.kill()
