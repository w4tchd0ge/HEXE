#!/usr/bin/env python3
"""B5 intercept arming via menu + palette."""
import sys, subprocess, os, shutil
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "b5lib.py")).read())
shutil.rmtree(QA + "/data", ignore_errors=True)
OP = origin()
s = S(30, 110)
cli(s, "nodeflate", "ws://127.0.0.1:%d/a" % OP)
cli(s, "basic", "ws://127.0.0.1:%d/b" % OP)
# sub-tab label click
(x, y), = s.find(r"WebSockets history")[:1]
s.click(x + 2, y, t=.5); check("sub-tab click -> view", s.has("Conn") and s.has("Flags"))
def title(): return ([l for l in s.sc.lines() if "WebSockets history" in l and "Intercept" not in l] or ["?"])[0].strip("┏┃ ▸━")
def chips():
    (hx, hy), = s.find(r"both ways|→ server only|← client only|to server|to client")[:1]; return hx, hy
print(title())
hx, hy = chips()
s.show("start")
# click direction chip
s.click(hx + 2, hy, t=.5); print("after dir chip click:", title()); s.show("dir chip")
s.click(hx + 2, hy, t=.5); print(title())
s.send("x", .4)   # clear
s.send("t", .4); print("t:", title()); s.send("t", .4); print("t:", title()); s.send("t", .4); print("t:", title())
s.send("m", .4); print("m:", title()); s.send("m", .4); print("m:", title()); s.send("m", .4); print("m:", title())
s.send("e", .4); print("e:", title()); s.send("e", .4)
s.send("x", .4); print("x:", title())
# text filter
s.send("/", .3); s.send("hello", .6); s.show("filter hello"); print(title())
s.send("\r", .4); s.send("\x1b", .3)
s.send("x", .3)
# wheel on table / viewer
s.wheel(30, 8, up=False, n=5); s.show("after wheel table")
# click on viewer area & drag select
s.send("g", .3); s.send("jj", .3); s.send("\r", .3)
rows = s.find(r"Message #")
print("viewer title", rows)
# right-click on viewer -> editor menu
s.click(20, 20, b=2, t=.5); s.show("viewer context menu")
s.send("\x1b", .3)
# right click on a row in table
s.send("\x1b[Z", .3)
s.click(30, 8, b=2, t=.5); s.show("row context menu")
s.send("\x1b", .3)
