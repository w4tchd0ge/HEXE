#!/usr/bin/env python3
"""H3 abuse: pairs of adversarial items; time Alt+W / Alt+B; hold Alt+W; RSS."""
import sys, os, subprocess, time, shutil
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "h3lib.py")).read())
shutil.rmtree(QA + "/data", ignore_errors=True)
oport = freeport()
org = subprocess.Popen([sys.executable, "-I", HERE + "/h3_origin.py", str(oport)], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
time.sleep(1)
s = S(40, 120)
PAIRS = [("/big", "/a8"), ("/alt1", "/alt2"), ("/rnd1", "/rnd2"), ("/bin", "/bin2"), ("/esc", "/esc2"), ("/utf16", "/badutf8")]
PATHS = []
for a, b in PAIRS:
    for p in (a, b):
        if p not in PATHS: PATHS.append(p)


def sh(title, n=None):
    print("=====", title)
    ls = [l for l in s.sc.lines() if l.strip() and l.strip("│┃ ") != ""]
    for l in (ls[:n] if n else ls): print(l)


def curl(path):
    return subprocess.run(["curl", "-s", "-m", "60", "-o", "/dev/null", "-x", "http://127.0.0.1:%d" % s.port, "http://127.0.0.1:%d%s" % (oport, path)], capture_output=True)


def send_resp(row):
    y = 5 + row
    s.click(30, y, t=1.5)
    for attempt in range(6):
        s.click(30, y, b=2, t=.8)
        mys = [yy for (x, yy) in s.find(r"Send to Comparer \(response")]
        if not mys: continue
        s.click(40, mys[0], t=.8)
        if "Sent to Comparer" in s.sc.lines()[-1]: return attempt
        s.send("\x1b", .3); s.pump(1.0)
    return False


def wait_done(maxs=60):
    t0 = time.time()
    while time.time() - t0 < maxs:
        if "Comparing" not in s.text(): break
        s.pump(.3)
    return round(time.time() - t0, 1)


def palette(q):
    s.send("\x1b[112;6u", .4); s.send(q, .4); s.send("\r", .6)


PAIRS = [("/rnd1", "/rnd2")]
PATHS = ["/rnd1", "/rnd2"]
def cpu():
    f = open("/proc/%d/stat" % s.pid).read().rsplit(")", 1)[1].split(); return (int(f[11]) + int(f[12])) / os.sysconf("SC_CLK_TCK")
def threads(): return len(os.listdir("/proc/%d/task" % s.pid))
try:
    for p in PATHS: curl(p)
    for i, p in enumerate(PATHS): print(p, send_resp(i + 1), "rss", s.rss())
    s.send(ALT("8"), .8)
    c0 = cpu(); t0 = time.time()
    s.send(ALT("w"), .5)
    print("status:", s.sc.lines()[-1].strip()[-40:], "| diff pane:", [l.strip(" │") for l in s.sc.lines() if "Comparing" in l][:2])
    # responsiveness: tab around and time screen update
    for k in ("\t", "\t", "j", "k"):
        t1 = time.time(); before = s.text(); s.send(k, .05)
        n = 0
        while s.text() == before and time.time() - t1 < 3: s.pump(.05); n += 1
        print("key", repr(k), "screen changed after", round(time.time() - t1, 2))
    for _ in range(50): os.write(s.fd, ALT("w")); s.pump(.02)
    print("threads", threads(), "rss", s.rss())
    wait_done(60)
    print("total wall", round(time.time() - t0, 1), "cpu", round(cpu() - c0, 1), "threads", threads(), "rss", s.rss())
    s.pump(3); print("idle cpu over 3s after:", round(cpu() - c0, 1))
finally:
    s.kill(); org.kill()
