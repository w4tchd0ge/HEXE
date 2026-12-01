#!/usr/bin/env python3
"""EG4: finding on a host with no traffic, then traffic + scan, edit assets, delete. usage: eg4_find.py mine|ref (classic)
Snapshots Findings, Target Services/Graph, Proxy pivot after each step; compare mine vs ref with a normaliser."""
import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from eg4lib import *
which = sys.argv[1]
port = 19200 if which == "mine" else 19201
a = App(MINE if which == "mine" else REF, "eg4f" + which, port, QA + "/find-" + which, shell="classic")
a.start(); a.walkthrough()


def tab(n, sub=None):
    a.click(tabx(a, n) + 1, 1, t=0.8)
    if sub:
        a.click(tabx(a, sub, 1) + 1, 2, t=0.9)


def graph(label):
    tab("Target", "Graph"); a.key("Home", t=0.5); a.key("Enter", t=1.0); a.snap(label + " graph", rows=(1, 24))
    a.key("Escape", t=0.4)


def views(label):
    tab("Findings"); a.snap(label + " findings", rows=(0, 8))
    a.key("Home", t=0.4); a.key(".", t=1.3); a.snap(label + " finding pivot", rows=(0, 30)); a.key("Escape", t=0.4)
    tab("Target", "Services"); a.snap(label + " services", rows=(1, 20))
    graph(label)


tab("Findings"); a.key("n", t=1.0)
# click "+ add asset"
y = [i for i, l in enumerate(a.screen().splitlines()) if "+ add asset" in l][0]
x = a.screen().splitlines()[y].find("+ add asset")
a.click(x + 2, y + 1, t=0.8)
a.key("Enter", t=0.8)
a.snap("asset prompt", rows=(0, 45))
a.text("localhost:18901", t=0.3); a.key("Enter", t=1.0)
a.snap("asset added", rows=(0, 14))
views("1 no traffic")
for i in range(5):
    proxy_get(port, "http://localhost:18901/late/%d?id=%d" % (i, i))
time.sleep(1.5)
views("2 traffic")
tab("Target", "Services"); a.import_scan(XML1); time.sleep(1.5)
views("3 scan")
# edit the finding's assets: change the asset, then remove it
tab("Findings")
def asset_row():
    for i, l in enumerate(a.screen().splitlines()):
        if "Asset " in l and "┃" in l:
            return i, l.find("Asset ")
a.click(asset_row()[1] + 4, asset_row()[0] + 1, t=0.6); a.key("Enter", t=0.6)
a.key("C-a", t=0.2); a.key("C-k", t=0.2); a.text("127.0.0.2:18902", t=0.3); a.key("Enter", t=1.0)
a.snap("asset changed", rows=(0, 14))
views("4 asset changed")
tab("Findings")
a.click(asset_row()[1] + 4, asset_row()[0] + 1, t=0.6)
a.key("Delete", t=0.8); a.snap("asset delete", rows=(0, 14)); a.key("y", t=0.8)
a.snap("asset edited", rows=(0, 14))
views("4b asset removed")
tab("Findings"); a.click(10, 5, t=0.5); a.key("Delete", t=0.8); a.snap("finding delete prompt", rows=(0, 10)); a.key("y", t=1.0)
a.snap("finding deleted", rows=(0, 10))
views("5 finding deleted")
a.dump()
pid, ca, _ = a.rss_cpu(); time.sleep(10); pid, cb, rss = a.rss_cpu()
print("idle 10s => %.2f%%" % ((cb - ca) / 10.0), "rss", rss)
t1 = time.time(); a.key("C-q", t=0.4); a.key("Enter", t=0.0)
while a.alive() and time.time() - t1 < 15:
    time.sleep(0.05)
print("quit took", round(time.time() - t1, 2))
