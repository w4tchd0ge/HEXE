#!/usr/bin/env python3
"""EG4 lifecycle. usage: eg4_life.py mine|ref fill N | quitearly DELAY | quitscope | quitflow | sigterm | kill9 | check
Project in target/qa-eg4/life-<which> (classic shell)."""
import sys, os, re, signal
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from eg4lib import *
which, mode = sys.argv[1], sys.argv[2]
d = QA + "/life-" + which
port = 19100 if which == "mine" else 19101
binary = MINE if which == "mine" else REF
fresh = mode == "fill"
a = App(binary, "eg4l" + which, port, d, shell="classic", fresh=fresh)


def logged():
    m = re.search(r"(\d+) logged", a.screen())
    return int(m.group(1)) if m else None


def quit_timed(label, keys=True, sig=None):
    t1 = time.time()
    if sig:
        pid, _, _ = a.rss_cpu()
        os.kill(pid, sig)
    else:
        a.key("Escape", t=0.0); a.key("C-q", t=0.3); a.key("Enter", t=0.0)
    while a.alive() and time.time() - t1 < 25:
        time.sleep(0.05)
    print("%s: quit took %.2f s" % (label, time.time() - t1), "STILL ALIVE" if a.alive() else "gone")


def scope_rule(kind, host):
    a.click(tabx(a, "Target") + 1, 1, t=0.8)
    a.click(tabx(a, "Scope", 1) + 1, 2, t=0.8)
    a.key(kind, t=0.5); a.text(host, t=0.3); a.key("Enter", t=0.6)


if mode == "fill":
    a.start(); a.walkthrough()
    a.click(tabx(a, "Target") + 1, 1, t=0.8); a.click(tabx(a, "Services", 1) + 1, 2, t=0.8)
    a.import_scan(XML1)
    a.click(tabx(a, "Canary") + 1, 1, t=1); a.key("n", t=0.8); a.key("Enter", t=1.2)
    tok = re.search(r"cnry_[0-9A-Za-z]+", a.screen()).group(0)
    open(d + "/token", "w").write(tok)
    scope_rule("a", "localhost"); scope_rule("e", "127.0.0.4")
    N = int(sys.argv[3])
    t0 = time.time()
    for t in flood(port, N, extra="&t=" + tok, hosts=["localhost:18901", "127.0.0.2:18902", "127.0.0.4:18901", "127.0.0.1:18910"]):
        t.join()
    time.sleep(3)
    a.click(tabx(a, "Proxy") + 1, 1, t=1)
    print("filled", N, "in", round(time.time() - t0, 1), "logged", logged())
    a.click(tabx(a, "Canary") + 1, 1, t=1.5)
    print(re.findall(r"Hits \(\d+\)", a.screen()), re.findall(r"raw·\d+", a.screen()))
    quit_timed("fill quit")
    sys.exit()

a.start(wait=0.0)
if mode == "quitearly":
    time.sleep(float(sys.argv[3]))
    quit_timed("quit %ss into reopen" % sys.argv[3])
elif mode == "check":
    time.sleep(6)
    a.walkthrough()
    a.click(tabx(a, "Proxy") + 1, 1, t=1)
    print("logged", logged())
    a.click(tabx(a, "Canary") + 1, 1, t=1.5)
    print(re.findall(r"Hits \(\d+\)", a.screen()), re.findall(r"raw·\d+", a.screen()), re.findall(r"cnry_[0-9A-Za-z]+", a.screen()), open(d + "/token").read())
    a.click(tabx(a, "Target") + 1, 1, t=0.8); a.click(tabx(a, "Scope", 1) + 1, 2, t=1.0)
    print([l.strip("│┃ ") for l in a.screen().splitlines() if "[x]" in l or "[ ]" in l])
    a.click(tabx(a, "Target") + 1, 1, t=0.8); a.click(tabx(a, "Services", 1) + 1, 2, t=1.0)
    a.snap("services", rows=(0, 12))
    a.dump(d + "/check.txt")
    quit_timed("check quit")
else:
    time.sleep(7)
    a.walkthrough()
    a.click(tabx(a, "Proxy") + 1, 1, t=1)
    print("reopened, logged", logged())
    if mode == "quitscope":
        scope_rule("e", "127.0.0.1:18910")
        quit_timed("quit right after scope edit")
    elif mode == "quitflow":
        th = flood(port, 6000, hosts=["localhost:18901", "127.0.0.1:18910"], extra="&t=" + open(d + "/token").read())
        time.sleep(1.5)
        quit_timed("quit while traffic flowing")
    elif mode == "sigterm":
        th = flood(port, 2000)
        time.sleep(1)
        quit_timed("SIGTERM", sig=signal.SIGTERM)
        print("terminal restored? pane state:", repr(a.screen()[-200:]) if a.alive() else "session gone")
    elif mode == "kill9":
        th = flood(port, 2000)
        time.sleep(1)
        pid, _, _ = a.rss_cpu()
        os.kill(pid, signal.SIGKILL)
        time.sleep(1.5)
        print("killed; alive", a.alive())
sh("pkill", "-f", "--config-dir %s/cfg" % d)
