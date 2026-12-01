#!/usr/bin/env python3
"""B5 intercept arming via menu + palette."""
import sys, subprocess, os, shutil
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "b5lib.py")).read())
shutil.rmtree(QA + "/data", ignore_errors=True)
OP = origin()
s = S(24, 100)
CA = QA + "/data/ca/hexe-ca-cert.pem"
s.send(ALT("W"), .8)
def arm(which):
    s.send("\x10", .4); s.send("WebSocket messages to the " + which, .4); s.send("\r", .4)
arm("server"); arm("client")
s.send("\x14", .4)
cl = cli(s, "tick", "ws://127.0.0.1:%d/chat" % OP, "TICK", "m1", "m2", wait=False)
cout = []
def pumpwait(t):
    end = time.time() + t
    while time.time() < end: s.pump(.2)
pumpwait(1.5)
s.send(ALT("I"), .6); s.show("handshake held")
s.send("\x06", 1.0)   # ctrl+f forward
s.show("after forward handshake")
pumpwait(2)
s.show("TICK held?")
s.send("\x06", .5)   # forward TICK
pumpwait(3.0)
s.show("after forward TICK; ticks & m1 held")
check("clients ticks held", s.has("← ws:text"))
check("m1 (to server) held concurrently", s.has("→ ws:text"))
# drop selected
s.send("\x04", .5); s.show("after ctrl+d")
# now selected: tick 0 (to client). edit it
s.send("\x1b[F", .2); s.send("-EDITED", .3); s.show("edited tick0")
s.send("\x06", .6)
pumpwait(1.2)
s.show("after forward edited tick0")
# Remaining: m2 -> forward; drop a tick; forward the rest
for i in range(6):
    s.send("\x06" if i % 2 else "\x04", .5); pumpwait(.6)
s.show("after several forward/drop")
s.send("\x14", .5)   # master off => should release? 
pumpwait(2)
s.show("master off")
print("CLIENT OUT:"); 
cl.terminate() if cl.poll() is None else None
print(cl.stdout.read())
s.send(ALT("W"), .6); s.show("WS history")
s.send("g", .3); s.send("\r", .3); s.send("\x1b[Z", .3); s.show("top")
s.send("jjj", .3); s.show("row 4?")
s.send("G", .4); s.show("last row")
s.send(ALT("H"), .5); s.show("HTTP history")
