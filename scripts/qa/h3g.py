#!/usr/bin/env python3
"""H3 abuse: big/adversarial/binary items fed via Proxy history response -> Send to Comparer."""
import sys, os, subprocess, time, shutil
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "h3lib.py")).read())
shutil.rmtree(QA + "/data", ignore_errors=True)
oport = freeport()
org = subprocess.Popen([sys.executable, "-I", HERE + "/h3_origin.py", str(oport)], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
time.sleep(1)
s = S(40, 120)
PATHS = sys.argv[1:] or ["/a8", "/b8"]


def sh(title):
    print("=====", title)
    for l in s.sc.lines():
        if l.strip() and l.strip("│┃ ") != "": print(l)


def curl(path):
    return subprocess.run(["curl", "-s", "-m", "60", "-o", "/dev/null", "-x", "http://127.0.0.1:%d" % s.port, "http://127.0.0.1:%d%s" % (oport, path)], capture_output=True)


def send_resp(row):
    y = 5 + row
    s.click(30, y, t=1.5); s.click(30, y, b=2, t=.8)
    mys = [yy for (x, yy) in s.find(r"Send to Comparer \(response")]
    if not mys: sh("no menu"); return False
    s.click(40, mys[0], t=1.0); return True


try:
    for p in PATHS: curl(p)
    s.send(ALT("2"), 1.0)
    for i in range(len(PATHS)): print(PATHS[i], send_resp(i + 1), s.sc.lines()[-1].strip()[-60:], "rss", s.rss())
    s.send(ALT("8"), .8); sh("comparer")
    t0 = time.time(); s.send(ALT("w"), .5)
    sh("after alt+w +0.5s")
    for _ in range(20):
        if "Comparing" not in s.text(): break
        s.pump(.5)
    print("elapsed", round(time.time() - t0, 1), "rss", s.rss())
    sh("final")
    t0 = time.time(); s.send(ALT("b"), .5)
    for _ in range(60):
        if "Comparing" not in s.text(): break
        s.pump(.5)
    print("bytes elapsed", round(time.time() - t0, 1), "rss", s.rss())
    sh("bytes final")
    t0 = time.time(); s.send(ALT("t"), 1.5); sh("hex"); print("hex", round(time.time() - t0, 1), s.rss())
finally:
    s.kill(); org.kill()
