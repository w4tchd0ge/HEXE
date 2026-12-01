#!/usr/bin/env python3
"""B5 intercept arming via menu + palette."""
import sys, subprocess, os, shutil
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "b5lib.py")).read())
shutil.rmtree(QA + "/data", ignore_errors=True)
OP = origin()
os.environ["NODEFLATE"] = "1"
s = S(40, 120)
print("rss start", s.rss())
for sc in ("big", "bigc"):
    print(sc, cli(s, sc, "ws://127.0.0.1:%d/big" % OP, t=60))
    print("rss", s.rss(), "alive", s.alive())
s.send(ALT("W"), .8); s.show("big")
s.send("G", .4)
for i in range(3):
    s.send("k", .3)
s.show("select")
s.send("G", .3); s.send("k", .3); s.send("k", .3); s.send("k", .3); s.send("k", .3); s.show("sel2")
