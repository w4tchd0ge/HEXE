#!/usr/bin/env python3
"""H3: editor selection in a read-only Proxy request pane -> Send to Comparer (selection); double-click token."""
import sys, os, subprocess, time, shutil
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "h3lib.py")).read())
shutil.rmtree(QA + "/data", ignore_errors=True)
oport = freeport()
org = subprocess.Popen([sys.executable, "-I", HERE + "/h3_origin.py", str(oport)], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
time.sleep(1)
s = S(40, 120)
try:
    subprocess.run(["curl", "-s", "-o", "/dev/null", "-x", "http://127.0.0.1:%d" % s.port, "http://127.0.0.1:%d/esc?a=1" % oport])
    s.send(ALT("2"), 1.0); s.click(30, 6, t=1.0)
    ys = [y for (x, y) in s.find(r"GET /esc")]
    print("req line y", ys)
    y = ys[-1]
    s.click(5, y, t=.3)
    s.send("\x1b[H", .1)
    for _ in range(4): s.send("\x1b[1;2C", .1)
    print([l for l in s.sc.lines() if "selected" in l])
    s.send("\x1b[112;6u", .4); s.send("Send to Comparer", .4); s.send("\r", .6); print(s.sc.lines()[-1].strip())
    # double click on token 'esc'
    s.dbl(10, y, t=.5); print([l for l in s.sc.lines() if "selected" in l])
    s.send("\x1b[112;6u", .4); s.send("Send to Comparer", .4); s.send("\r", .6)
    s.send(ALT("8"), .6)
    for l in s.sc.lines()[1:6]: print(l[:120])
finally:
    s.kill(); org.kill()
