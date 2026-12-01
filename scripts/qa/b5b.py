#!/usr/bin/env python3
"""B5 traffic + viewer."""
import sys, subprocess, os
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "b5lib.py")).read())
OP = freeport()
while any(freeport() == 0 for _ in ()): pass
org = subprocess.Popen([sys.executable, HERE + "/b5_origin.py", str(OP), QA + "/o.crt", QA + "/o.key"], stdout=subprocess.PIPE); org.stdout.readline()
CA = QA + "/data/ca/hexe-ca-cert.pem"
s = S(40, 120)
def cli(sc, url, *x, t=15):
    p = subprocess.Popen([sys.executable, HERE + "/b5cli.py", sc, str(s.port), url, CA, *x], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    end = time.time() + t
    while p.poll() is None and time.time() < end: s.pump(.2)
    if p.poll() is None: p.kill(); print("CLIENT TIMEOUT")
    return p.stdout.read()
print(cli("basic", "ws://127.0.0.1:%d/chat" % OP))
s.send(ALT("W"), .8); s.show("ws basic")
print(cli("nodeflate", "ws://127.0.0.1:%d/nd" % OP))
s.show("after nodeflate")
print(cli("basic", "wss://localhost:%d/sec" % (OP + 1)))
s.show("after wss")
s.send("g", .3); s.send("\r", .4); s.show("first row enter")
s.send("\x1b", .2)
s.kill(); org.kill()
