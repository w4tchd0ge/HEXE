#!/usr/bin/env python3
"""B5 viewer: binary hex, close codes, alt+t, b, mouse select/double-click, resize."""
import sys, subprocess, os, shutil
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "b5lib.py")).read())
shutil.rmtree(QA + "/data", ignore_errors=True)
OP = freeport()
org = subprocess.Popen([sys.executable, HERE + "/b5_origin.py", str(OP), QA + "/o.crt", QA + "/o.key"], stdout=subprocess.PIPE); org.stdout.readline()
s = S(40, 120)
CA = QA + "/data/ca/hexe-ca-cert.pem"
def cli(sc, url, *x, t=15):
    p = subprocess.Popen([sys.executable, HERE + "/b5cli.py", sc, str(s.port), url, CA, *x], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    end = time.time() + t
    while p.poll() is None and time.time() < end: s.pump(.2)
    if p.poll() is None: p.kill(); print("CLIENT TIMEOUT")
    return p.stdout.read()
cli("nodeflate", "ws://127.0.0.1:%d/nd" % OP)
s.send(ALT("W"), .8)
s.send("g", .3)
s.send("jj", .4); s.show("binary row #3 (expect hex default)")
check("binary hex default", s.has("00 01 ff fe"), "")
s.send(ALT("t"), .4); s.show("after alt+t"); 
check("alt+t -> text", s.has("\\x00") or s.has("bin"))
s.send("b", .4); s.show("after b in table")
s.send("b", .4)
# close rows: last rows
s.send("G", .4); s.show("last row close")
s.send("k", .4); s.show("prev (client close)")
# mouse: click row 4 of the table (y)
rows = s.find(r"#\d+\s+#1")
print(rows[:3])
y = rows[0][1] + 1
s.click(30, y, t=.4); s.show("mouse click row")
s.dbl(30, y + 1); s.show("mouse dbl row")
s.send("\x1b[Z", .3)
for (r, c) in ((16, 60), (15, 60), (8, 20), (24, 80), (60, 200)):
    s.size(r, c); s.pump(.6); s.show("size %dx%d" % (r, c)); check("alive %dx%d" % (r, c), s.alive())
s.size(40, 120); s.pump(.5)
s.kill(); org.kill()
