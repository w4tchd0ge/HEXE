#!/usr/bin/env python3
"""EG5: first look. Lens shell, nmap import + traffic by name, Map tree and card. usage: eg5_explore.py [shell]"""
import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from eg5_seed import *  # noqa

shell = sys.argv[1] if len(sys.argv) > 1 else "lens"
a = App(MINE, "eg5x", 19500, QA + "/explore-" + shell, shell=shell)
a.start(); a.walkthrough()
a.snap("start")
if shell == "lens":
    a.goto("m")
else:
    a.key("C-S-p", t=0.8); a.text("target", t=0.6); a.snap("palette target")
    a.key("Escape")
a.snap("map empty")
a.import_scan(SCAN_A)
a.snap("after import")
seed(a.port)
time.sleep(2)
a.snap("after seed")
a.key("Home"); a.key("Right"); a.snap("expand 1")
a.key("Down"); a.key("Right"); a.snap("expand 2")
a.key("Down"); a.key("Right"); a.snap("expand 3")
a.dump()
print(a.d + "/out.txt")
