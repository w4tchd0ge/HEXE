#!/usr/bin/env python3
"""EG2: classic-shell sanity pass of unchanged surfaces (pivot popups, graph breadcrumbs). usage: eg2_sanity.py mine|ref"""
import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from eg2lib import *
which = sys.argv[1]
a = App(MINE if which == "mine" else REF, "eg2s" + which, 18995 if which == "mine" else 18996, QA + "/runs-" + which, shell="classic")
a.start(); a.walkthrough()
TAB = {"proxy": 15, "target": 38, "logger": 77, "findings": 86}


def tab(n): a.click(TAB[n], 1, t=0.8)


tab("target"); a.click(14, 2); a.import_scan(XML1)
for i in range(3): proxy_get(a.port, "http://localhost:18901/s%d?a=%d" % (i, i))
proxy_get(a.port, "http://127.0.0.2:18902/z?q=1")
time.sleep(1)
tab("proxy"); a.key("Home", t=0.4); a.key("M-f", t=1.0)


def pv(label, tabname):
    tab(tabname)
    a.key("Home", t=0.5); time.sleep(0.8); a.key(".", t=1.3); a.snap(label, rows=(0, 40)); a.key("Escape", t=0.4)


pv("proxy row pivot", "proxy")
pv("logger row pivot", "logger")
pv("findings row pivot", "findings")
tab("target"); a.click(14, 2); a.key("Home", t=0.6); a.key(".", t=1.3); a.snap("services host pivot", rows=(0, 40)); a.key("Escape", t=0.4)
a.key("Right", t=0.5); a.key("Down", t=0.5); a.key(".", t=1.3); a.snap("services service pivot", rows=(0, 40)); a.key("Escape", t=0.4)
tab("target"); a.click(50, 2, t=0.8); a.key("Home", t=0.4); a.key("Enter", t=1.0); a.snap("graph L1", rows=(1, 16))
a.key("Down", t=0.3); a.key("Enter", t=1.0); a.snap("graph L2", rows=(1, 16))
a.key("Escape", t=0.8); a.snap("graph back1", rows=(1, 16))
a.key("Left", t=0.8); a.snap("graph back2", rows=(1, 16))
a.key("Right", t=0.8); a.snap("graph forward", rows=(1, 16))
a.key(".", t=1.2); a.snap("graph pivot", rows=(1, 40)); a.key("Escape", t=0.3)
tab("proxy"); a.key("Home", t=0.4); a.key("Enter", t=1.0); a.snap("proxy detail (derived line)", rows=(0, 20))
a.key("C-q"); a.key("Enter", t=1.5)
a.dump(); print(a.d + "/out.txt")
