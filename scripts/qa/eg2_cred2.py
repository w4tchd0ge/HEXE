#!/usr/bin/env python3
"""EG2: classic Graph view shows a credential on host 127.0.0.3 after add/edit/delete? Reuses target/qa-eg2/rung-<which> (run eg2_graph.py first). usage: eg2_cred2.py mine|ref"""
import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from eg2lib import *

which = sys.argv[1]
a = App(MINE if which == "mine" else REF, "eg2k" + which, 18970 if which == "mine" else 18971, QA + "/rung-" + which, shell="classic", fresh=False)
a.start(); a.walkthrough()
TAB = {"proxy": 15, "target": 38, "findings": 86}
a.click(TAB["target"], 1)


def focus_host(addr):
    a.click(50, 2, t=0.8); a.key("Escape", t=0.3); a.click(50, 2, t=0.6)
    s = a.screen().splitlines()
    for y, l in enumerate(s):
        if "  " + addr + "  host" in l or l.split("┃")[1:2] and (" " + addr + "  host") in l:
            a.click(8, y + 1, t=0.4); a.key("Enter", t=1.0); return True
    return False


a.click(14, 2); a.import_scan(XML1) if False else None
print("focus", focus_host("127.0.0.3")); a.snap("before cred", rows=(1, 14))
a.click(38, 2, t=0.8); a.key("a", t=0.8)
a.text("cred1"); a.key("Tab", "Tab"); a.text("bob"); a.key("Tab", "Tab"); a.text("127.0.0.3"); a.key("Tab"); a.text("pw"); a.key("Enter", t=1.2)
a.snap("creds", rows=(0, 8))
print("focus", focus_host("127.0.0.3")); a.snap("after add", rows=(1, 14))
a.click(38, 2, t=0.8); a.key("Enter", t=0.8); a.key("Tab", "Tab", "Tab", "Tab"); a.key(*(["BSpace"] * 12), t=0.3); a.text("127.0.0.2"); a.key("Enter", t=1.2)
a.snap("creds edited", rows=(0, 8))
print("focus", focus_host("127.0.0.3")); a.snap(".3 after edit", rows=(1, 14))
print("focus", focus_host("127.0.0.2")); a.snap(".2 after edit", rows=(1, 14))
a.click(38, 2, t=0.8); a.key("Delete", t=0.6); a.key("Delete", t=1.0); a.snap("creds deleted", rows=(0, 8))
print("focus", focus_host("127.0.0.2")); a.snap(".2 after delete", rows=(1, 14))
a.key("C-q"); a.key("Enter", t=1.5)
a.dump(a.d + "/out2.txt"); print(a.d + "/out2.txt")
