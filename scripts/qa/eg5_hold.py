#!/usr/bin/env python3
"""EG5 P6: open something (keys), send traffic, diff the screen while it is open, close, show.
usage: eg5_hold.py <sock> <proxy port> <open ops (eg5_drive syntax, ';'-separated)> <close ops> [path-prefix]"""
import sys, os, subprocess, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from eg5lib import req

sock, port, open_ops, close_ops = sys.argv[1], int(sys.argv[2]), sys.argv[3], sys.argv[4]
prefix = sys.argv[5] if len(sys.argv) > 5 else "held"
D = os.path.join(os.path.dirname(os.path.abspath(__file__)), "eg5_drive.py")


def scr():
    return subprocess.run(["tmux", "-L", sock, "capture-pane", "-p", "-t", "qa"], capture_output=True, text=True).stdout


def drive(ops):
    if ops:
        subprocess.run(["python3", D, sock] + ops.split(";"), capture_output=True)


drive(open_ops)
time.sleep(0.5)
s0 = scr()
for i in range(3):
    req(port, "GET", "http://localhost:18901/%s%d?id=%d" % (prefix, i, i))
time.sleep(2.5)
s1 = scr()
diff = [(x, y) for x, y in zip(s0.splitlines(), s1.splitlines()) if x.rstrip() != y.rstrip()]
print("changed rows while open:", len(diff))
for x, y in diff[:12]:
    print("-", x.rstrip()[:200]); print("+", y.rstrip()[:200])
drive(close_ops)
time.sleep(1.5)
print("--- after close")
for l in scr().splitlines():
    if l.replace("│", " ").replace("┃", " ").strip():
        print(l.rstrip()[:200])
