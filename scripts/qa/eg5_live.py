#!/usr/bin/env python3
"""EG5 P6: live refresh of the classic Graph view while idle / wheel / press-hold / menu / dialog.
usage: eg5_live.py   (needs eg5_origin.py running)"""
import sys, os, threading
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from eg5_seed import *  # noqa

a = App(MINE, "eg5l", 19502, QA + "/live", shell="classic", cols=160, rows=45)
a.start(); a.walkthrough()
classic_import(a, SCAN_A)
seed(a.port)
time.sleep(1.5)
a.key("C-S-p", t=0.8); a.text("show entity graph", t=0.6); a.key("Enter", t=1.0)
a.key("Enter", t=1.2)          # focus localhost


def sel_row(s=None):
    for y, l in enumerate((s or a.screen()).splitlines()):
        if "▸ →" in l or "│▸" in l:
            return y, l.strip()[:120]
    return None


def body(s):
    return "\n".join(s.splitlines()[2:-1])


def select(needle):
    p = find(a, needle)
    if p:
        a.click(p[0] + 3, p[1], t=0.8)
    return p


report = []
select("GET /search  2")
s0 = a.screen(); r0 = sel_row(s0)
a.snap("A0 selected GET /search")
# (a) idle: a new path that sorts above, and one below
req(a.port, "GET", "http://localhost:18901/aaa")
req(a.port, "GET", "http://localhost:18901/zzz")
time.sleep(1.5)
s1 = a.snap("A1 idle after 2 new endpoints"); r1 = sel_row(s1)
report.append("(a) idle: before %r after %r" % (r0, r1))
time.sleep(9)
a.snap("A2 after 9s (plus marks gone?)")

# (b) wheel while traffic flows
stop = threading.Event()
def pump():
    i = 0
    while not stop.is_set():
        req(a.port, "GET", "http://localhost:18901/wheel%d" % i); i += 1
        time.sleep(0.1)
t = threading.Thread(target=pump); t.start()
rb0 = sel_row()
for i in range(20):
    a.tm("send-keys", "-t", "qa", "-l", "\x1b[<65;90;20M")
    time.sleep(0.1)
for i in range(20):
    a.tm("send-keys", "-t", "qa", "-l", "\x1b[<64;90;20M")
    time.sleep(0.1)
stop.set(); t.join()
time.sleep(1.5)
rb1 = sel_row()
a.snap("B wheel + traffic")
report.append("(b) wheel: before %r after %r" % (rb0, rb1))

# (c) press-hold on a row, traffic arrives, release
p = find(a, "GET /search  ")
a.tm("send-keys", "-t", "qa", "-l", "\x1b[<0;%d;%dM" % (p[0] + 3, p[1]))
time.sleep(0.3)
sc0 = body(a.screen())
req(a.port, "GET", "http://localhost:18901/aab")   # sorts above /search
req(a.port, "GET", "http://localhost:18901/aac")
time.sleep(2.0)
sc1 = body(a.screen())
report.append("(c) press-hold: screen changed while held: %s" % (sc0 != sc1))
a.snap("C1 held")
a.tm("send-keys", "-t", "qa", "-l", "\x1b[<0;%d;%dm" % (p[0] + 3, p[1]))
time.sleep(1.5)
s = a.snap("C2 released")
report.append("(c) after release selected: %r" % (sel_row(s),))

# (d) context menu open
a.key(".", t=1.2)
sd0 = a.screen()
req(a.port, "GET", "http://localhost:18901/aad")
time.sleep(2.0)
sd1 = a.screen()
report.append("(d) menu: screen changed while menu open: %s" % (sd0 != sd1))
a.snap("D1 menu open")
a.key("Escape", t=1.5)
a.snap("D2 menu closed")

# (e) dialog open (palette)
a.key("C-S-p", t=0.8)
se0 = a.screen()
req(a.port, "GET", "http://localhost:18901/aae")
time.sleep(2.0)
se1 = a.screen()
report.append("(e) palette: screen changed while open: %s" % (se0 != se1))
a.key("Escape", t=1.5)
a.snap("E2 palette closed")
r = a.rss_cpu()
time.sleep(20)
r2 = a.rss_cpu()
report.append("idle cpu over 20s: %.1f%% rss %d KiB" % ((r2[1] - r[1]) / 100.0 / 20 * 100, r2[2]))
a.snap("F final")
a.dump()
print("\n".join(report))
a.key("C-q"); a.key("Enter", t=1.5)
a.kill()
