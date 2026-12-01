#!/usr/bin/env python3
"""EG2: classic-shell Target > Graph view freshness across imports, traffic, findings, credentials. usage: eg2_graph.py mine|ref"""
import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from eg2lib import *

which = sys.argv[1]
a = App(MINE if which == "mine" else REF, "eg2g" + which, 18960 if which == "mine" else 18961, QA + "/rung-" + which, shell="classic")
a.start(); a.walkthrough()
TAB = {"proxy": 15, "target": 38, "findings": 86}


def tab(n): a.click(TAB[n], 1, t=0.8)


def graph_all(label, nhosts=7):
    tab("target"); a.click(50, 2, t=0.8)
    a.key("Escape", t=0.3)
    for i in range(nhosts):
        a.click(50, 2, t=0.6)           # (re)open Graph roots
        a.key("Home", t=0.3)
        for _ in range(i): a.key("Down", t=0.25)
        a.key("Enter", t=1.0)
        a.snap("%s host#%d" % (label, i), rows=(1, 22))


def pivot_menu(label):
    tab("proxy")
    a.key("Home", t=0.4); a.key(".", t=1.2); a.snap(label + " proxy-row pivot", rows=(0, 30)); a.key("Escape")


tab("target"); a.click(14, 2); a.import_scan(XML1)
for i, (u, h) in enumerate([("http://localhost:18901/byname?a=1&b=2", None), ("http://127.0.0.2:18902/byaddr?id=7", "Cookie: sid=abc")]):
    proxy_get(a.port, u, *( [h] if h else []))
time.sleep(1)
graph_all("A after scan1+traffic")
tab("target"); a.click(14, 2); a.import_scan(XML2)
proxy_get(a.port, "http://127.0.0.4:18901/new?z=1")
time.sleep(1)
graph_all("B after scan2")
# finding on request 1 (Alt+F in Proxy history)
tab("proxy"); a.key("Home", t=0.4); a.key("M-f", t=1.0)
graph_all("C after finding")
tab("findings"); a.snap("findings tab", rows=(0, 12))
# delete finding
a.click(30, 6, t=0.5); a.key("Delete", t=0.8); a.key("y", t=1.2); a.snap("findings after delete", rows=(0, 12))
graph_all("D after finding delete")
# credential add (hosts hint 127.0.0.3), then delete
tab("target"); a.click(38, 2, t=0.8); a.key("a", t=0.8)
a.text("cred1"); a.key("Tab", "Tab"); a.text("bob"); a.key("Tab", "Tab"); a.text("127.0.0.3"); a.key("Tab"); a.text("pw"); a.key("Enter", t=1.2)
a.snap("creds tab", rows=(0, 10))
graph_all("E after cred add")
tab("target"); a.click(38, 2, t=0.8); a.key("Delete", t=0.6); a.key("Delete", t=1.0); a.snap("creds after delete", rows=(0, 10))
graph_all("F after cred delete")
a.key("C-q"); a.key("Enter", t=1.5)
a.dump(); print(a.d + "/out.txt")
