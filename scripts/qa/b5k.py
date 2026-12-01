#!/usr/bin/env python3
"""B5 intercept arming via menu + palette."""
import sys, subprocess, os, shutil
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "b5lib.py")).read())
shutil.rmtree(QA + "/data", ignore_errors=True)
OP = origin()
import re
s = S(40, 120)
s.send(ALT("W"), .8)
p = cli(s, "burst", "ws://127.0.0.1:%d/burst" % OP, t=60)
print(p)
s.pump(6)
s.send("G", .5)
ids = set()
def grab():
    for l in s.sc.lines():
        m = re.match(r"\W*[▸ ]*\s*#(\d+)\s+#1 ", l.replace("┃", " ").replace("│", " "))
        if m: ids.add(int(m.group(1)))
grab()
for i in range(400):
    s.send("\x1b[5~", .05); grab()
ids = sorted(ids); print(len(ids), ids[0], ids[-1])
miss = [b for a, b in zip(ids, ids[1:]) if b != a + 1]
print("gaps after:", miss[:20])
print("missing count in range:", (ids[-1] - ids[0] + 1) - len(ids))
