#!/usr/bin/env python3
"""B5 intercept arming via menu + palette."""
import sys, subprocess, os, shutil
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "b5lib.py")).read())
shutil.rmtree(QA + "/data", ignore_errors=True)
OP = origin()
s = S(24, 80)
s.send(ALT("W"), .8)
s.click(30, 6, b=2, t=.5)
(x, y), = s.find(r"Intercept messages to the server")[:1]
s.click(x + 3, y, t=.2); t = s.text(); print("TOAST?", [l for l in t.split("\n") if "armed" in l or "WS" in l])
s.show("after arming ->")
check("toast armed", "armed" in t and "starts" in t, "")
check("status WS ->", "WS →" in t)
# palette for the other direction
s.send("\x10", .5); s.send("client", .5); s.show("palette 'client'")
s.send("\r", .5); t = s.show("after palette arm") or s.text()
t = s.text()
check("status WS →←", "WS →←" in t)
# muted style check
for (x, y) in s.find("WS →←")[:1]:
    c = s.cellat(x, y); print("cell WS style fg", c.fg, c.at)
# Now ctrl+t
s.send("\x14", .5); s.show("master on"); t = s.text()
cl = cli(s, "interactive", "ws://127.0.0.1:%d/chat" % OP, "3", wait=False)
s.pump(1.5); s.show("held? (proxy view)")
s.send(ALT("I"), .6); s.show("Intercept view")
