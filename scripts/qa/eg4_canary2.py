#!/usr/bin/env python3
"""EG4: Canary sweep on a few thousand rows + toggle/rename/delete with the list focused (classic shell).
usage: eg4_canary2.py mine|ref [N]"""
import sys, os, re, base64, binascii
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from eg4lib import *
which = sys.argv[1]
N = int(sys.argv[2]) if len(sys.argv) > 2 else 3000
port = {"mine": 19030, "ref": 19031}[which]
d = QA + "/canary2-%s" % which
a = App(MINE if which == "mine" else REF, "eg4d" + which, port, d, shell="classic")
a.start(); a.walkthrough()
a.click(tabx(a, "Canary") + 1, 1, t=1)
a.key("n", t=0.8); a.key("Enter", t=1.2)
tok = re.search(r"cnry_[0-9A-Za-z]+", a.screen()).group(0)
print("token", tok)
rot = base64.b64encode(binascii.hexlify(tok.encode())).decode().rstrip("=")
# 3000 echo requests carrying the rot13 form (not yet a match form), plus 3000 background rows
for t in flood(port, N, extra="&r=" + rot, hosts=["127.0.0.1:18910"]):
    t.join()
for t in flood(port, N // 2, hosts=["localhost:18901", "127.0.0.2:18902"]):
    t.join()
time.sleep(2)
a.snap("no hits yet", rows=(0, 8))
pid, c0, rss0 = a.rss_cpu()
# focus forms strip: click on Forms pane border
a.click(60, 2, t=0.8)
a.snap("forms focused", rows=(0, 6))
a.key("a", t=0.8)
a.snap("add prompt", rows=(0, 40))
a.text("hex -> base64", t=0.4)
a.key("Enter", t=0.5)
t0 = time.time()
for _ in range(60):
    time.sleep(0.5)
    s = a.screen()
    m = re.search(r"Hits \((\d+)\)", s)
    if m and int(m.group(1)) > 0:
        break
print("sweep until first hits count", m.group(1) if m else None, "after", round(time.time() - t0, 1), "s")
time.sleep(3)
s = a.screen()
print(re.findall(r"Hits \(\d+\)", s), re.findall(r"hex[^ ]*", s)[:2])
a.snap("after sweep", rows=(0, 14))
# responsive during sweep?
t1 = time.time(); a.key("Home", t=0.0)
pid, c1, rss1 = a.rss_cpu()
print("rss before/after KiB", rss0, rss1, "cpu ticks", c1 - c0)
# list-focused lifecycle
a.click(10, 3, t=0.8)
a.key("space", t=1.0); a.snap("deactivated", rows=(0, 8))
a.key("space", t=1.0); a.snap("reactivated", rows=(0, 8))
a.key("F2", t=0.8); a.snap("rename prompt", rows=(0, 24))
a.key("C-a", t=0.2); a.key("C-k", t=0.2); a.text("renamed1", t=0.3); a.key("Enter", t=1.0); a.snap("renamed", rows=(0, 8))
pid, ca, _ = a.rss_cpu(); time.sleep(20); pid, cb, rss = a.rss_cpu()
print("idle 20s => %.2f%%" % ((cb - ca) / 20.0), "rss", rss)
a.dump()
a.key("C-q", t=0.5); a.key("Enter", t=2.0)
a.out = []
a.start(wait=4); a.walkthrough()
a.click(tabx(a, "Canary") + 1, 1, t=1.5)
a.snap("reopened", rows=(0, 10))
a.click(10, 3, t=0.5)
a.key("Delete", t=0.8); a.snap("delete prompt", rows=(0, 24)); a.key("y", t=1.0); a.key("Enter", t=1.0)
a.snap("after delete", rows=(0, 10))
a.dump(d + "/out2.txt")
t1 = time.time(); a.key("C-q", t=0.4); a.key("Enter", t=0.0)
while a.alive() and time.time() - t1 < 15:
    time.sleep(0.05)
print("quit took", round(time.time() - t1, 2))
