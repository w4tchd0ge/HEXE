#!/usr/bin/env python3
"""H3: Send to Comparer from Intercept queue rows, Target contents, Logger, Ritual results."""
import sys, os, subprocess, time
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "h3lib.py")).read())

import shutil; shutil.rmtree(QA + "/data", ignore_errors=True)
oport = freeport()
org = subprocess.Popen([sys.executable, "-I", HERE + "/b7_origin.py", str(oport)], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
time.sleep(.8)
s = S(40, 120)
procs = []


def sh(title, filt=True):
    print("=====", title)
    for l in s.sc.lines():
        if l.strip() and not (filt and (l.strip("│┃ ") == "" )): print(l)


def curl(path, bg=False):
    c = ["curl", "-s", "-m", "20", "-x", "http://127.0.0.1:%d" % s.port, "http://127.0.0.1:%d%s" % (oport, path)]
    if bg:
        p = subprocess.Popen(c, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL); procs.append(p); return p
    return subprocess.run(c, capture_output=True)


try:
    for p in ("/echo?a=1", "/resp"): curl(p)
    s.size(40, 200)
    s.send(ALT("2"), .8); s.click(30, 6, t=.8); s.send("\x12", .6)
    s.send(ALT("3"), .8)
    s.click(20, 8, t=.4)
    s.send("\x1b[H", .1)
    for _ in range(4): s.send("\x1b[1;2C", .1)
    sh("recast selection")
    s.send("\x1b[112;6u", .4); s.send("Send to Comparer", .4); s.send("\r", .6); print("sel:", s.sc.lines()[-1].strip())
    s.send(ALT("8"), .6); sh("comparer wide")
finally:
    for p in procs: p.kill()
    s.kill(); org.kill()
