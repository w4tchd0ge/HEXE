#!/usr/bin/env python3
"""H3: send to Comparer from Proxy history, Recast, Target, Logger, editor selection."""
import sys, os, subprocess, time
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "h3lib.py")).read())

oport = freeport()
org = subprocess.Popen([sys.executable, "-I", HERE + "/b7_origin.py", str(oport)], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
time.sleep(.8)
s = S(40, 120)
try:
    def curl(path):
        return subprocess.run(["curl", "-s", "-m", "10", "-x", "http://127.0.0.1:%d" % s.port, "http://127.0.0.1:%d%s" % (oport, path)], capture_output=True)
    for p in ("/echo?a=1", "/echo?a=2", "/resp"):
        r = curl(p); print(p, r.returncode, len(r.stdout))
    def sh(title):
        print("=====", title)
        for l in s.sc.lines():
            if l.strip(): print(l)
    s.send(ALT("2"), .8)
    def pick_menu(row_y, label):
        s.click(30, row_y, t=.8); s.click(30, row_y, b=2, t=.8)
        ys = [i for i, l in enumerate(s.sc.lines()) if label in l]
        s.click(40, ys[0] + 1, t=.6); print(s.sc.lines()[-1].strip())
    s.click(30, 7, t=.8)
    s.send("G", .6); s.send("k", .6); s.send("\x12", .8)  # ctrl+r
    s.send(ALT("3"), .8); sh("recast")
    s.send("\x1b[112;6u", .4); s.send("Send response to Comparer", .4); s.send("\r", .6)
    print("NO RESPONSE:", s.sc.lines()[-1].strip())
    s.send("\x1b[32;5u", 1.5); sh("after send ctrl+space")
    s.send("\x1b[112;6u", .4); s.send("Send response to Comparer", .4); s.send("\r", .6)
    print("RESP (focus req):", s.sc.lines()[-1].strip())
    s.send("\x1b[112;6u", .4); s.send("Send to Comparer", .4); s.send("\r", .6)
    print("REQ:", s.sc.lines()[-1].strip())
    s.click(100, 6, t=.5); sh("click response pane")
    s.send("\x1b[112;6u", .4); s.send("Send response to Comparer", .4); s.send("\r", .6)
    print("RESP (focus resp):", s.sc.lines()[-1].strip())
    s.click(100, 6, b=2, t=.5); sh("rclick response")
    s.send("\x1b", .3)
    s.click(10, 6, b=2, t=.5); sh("rclick request")
    s.send("\x1b", .3)
    s.send(ALT("8"), .6); sh("comparer")
finally:
    s.kill(); org.kill()
