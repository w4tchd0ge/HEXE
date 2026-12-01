import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from j1lib import *
ARGS = ["--project", "j1g", "--config-dir", os.path.join(Q, "cfg1"), "--data-dir", os.path.join(Q, "data1")]
t = T(40, 120, args=ARGS)
L = lambda: t.sc.lines()
t.send("\x1b2", .4)
def sel(): return [l[:40] for l in L()[:20] if "▸" in l and "HTTP" not in l]
print("sel before:", sel())
for which, key in (("help", "?"), ("palette", "\x10")):
    t.send(key, .4)
    t.click(4, 8, t=.5)   # outside box, over history row
    print(which, "click outside: open?", ("Keyboard shortcuts" in t.sc.text()) or ("Command palette" in t.sc.text()), "sel after:", sel(), "|", L()[-1].strip()[:50])
t.send("?", .4)
t.click(60, 12, t=.4); print("click on a row inside: still open", "Keyboard shortcuts" in t.sc.text())
t.click(60, 4, t=.4); print("click filter line inside: still open", "Keyboard shortcuts" in t.sc.text())
t.click(60, 1, 0, t=.3)
print("click on tab bar: open?", "Keyboard shortcuts" in t.sc.text())
# right click outside, middle click, drag
t.send("?", .4)
t.click(60, 12, b=2, t=.3); print("right click inside:", "Keyboard shortcuts" in t.sc.text(), L()[-1].strip()[:40])
t.click(60, 12, b=1, t=.3); print("middle click inside:", "Keyboard shortcuts" in t.sc.text())
t.click(3, 8, b=2, t=.3); print("right click outside:", "Keyboard shortcuts" in t.sc.text(), "menu?", "Copy" in t.sc.text() or "Send to" in t.sc.text())
t.send("\x1b", .3)
# wheel outside while help open
t.send("?", .4); t.wheel(3, 8, t=.3); print("wheel outside: open", "Keyboard shortcuts" in t.sc.text(), [l for l in L() if "above" in l or "more" in l][:1])
t.send("\x1b", .3)
# palette: click on a row runs it; wheel
t.send("\x10", .4); t.wheel(60, 12); print("palette wheel sel row:", [l.strip()[:60] for l in L() if "▸" in l and "Command" not in l][:2])
# rapid open/close
for i in range(200):
    t.send("?" if i % 2 == 0 else "\x1b", .0)
t.pump(.8); print("after rapid: ", "Keyboard shortcuts" in t.sc.text(), L()[-1].strip()[:50], t.alive())
for i in range(100):
    t.send("\x1bOP\x1b\x10\x1b", 0)
t.pump(1); print("after rapid2:", L()[-1].strip()[:70], t.alive())
t.kill()
