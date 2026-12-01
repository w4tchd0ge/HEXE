#!/usr/bin/env python3
"""EG2: credential add/edit(host hint)/delete freshness in the Map card. usage: eg2_cred.py mine|ref [shell]"""
import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from eg2lib import *

which = sys.argv[1]; shell = sys.argv[2] if len(sys.argv) > 2 else "lens"
a = App(MINE if which == "mine" else REF, "eg2c" + which, 18920 if which == "mine" else 18921, QA + "/runc-" + which, shell=shell)
a.start(); a.walkthrough()
a.goto("m"); a.import_scan(XML1); a.import_scan(XML2)
CARD = (0, 20)


def card(label, row):
    # move cursor to host row `row` (0-based) from Home
    a.key("Home", t=0.4)
    for _ in range(row):
        a.key("Down", t=0.4)
    time.sleep(0.8)
    a.snap(label, rows=CARD)


def hosts():
    a.click(22, 1)  # surface tab


a.snap("map base", rows=CARD)
a.click(38, 1); a.key("a")
a.text("cred1"); a.key("Tab", "Tab"); a.text("bob"); a.key("Tab", "Tab"); a.text("127.0.0.3"); a.key("Tab"); a.text("pw"); a.key("Enter", t=1.0)
a.snap("creds list after add", rows=(0, 8))
a.click(22, 1)
card("host .3 after add", 2)
card("host .2 after add", 1)
# edit: hosts -> 127.0.0.2
a.click(38, 1); a.key("Enter"); a.key("Tab", "Tab", "Tab", "Tab")
a.key(*(["BSpace"] * 12), t=0.3); a.text("127.0.0.2"); a.key("Enter", t=1.0)
a.snap("creds list after edit", rows=(0, 8))
a.click(22, 1)
card("host .3 after edit", 2)
card("host .2 after edit", 1)
# delete
a.click(38, 1); a.key("Delete", t=0.8); a.snap("delete prompt", rows=(10, 30)); a.key("Delete", t=1.0)
a.snap("creds list after delete", rows=(0, 8))
a.click(22, 1)
card("host .3 after delete", 2)
card("host .2 after delete", 1)
a.key("C-q"); a.key("Enter", t=1.5)
a.dump(); print(a.d + "/out.txt")
