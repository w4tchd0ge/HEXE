#!/usr/bin/env python3
"""EG2: finding create/edit/delete freshness. usage: eg2_find.py mine|ref [shell]. Needs target/qa-eg2/origin.py running."""
import sys
sys.path.insert(0, __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
from eg2lib import *

which = sys.argv[1]; shell = sys.argv[2] if len(sys.argv) > 2 else "lens"
a = App(MINE if which == "mine" else REF, "eg2" + which, 18910 if which == "mine" else 18911, QA + "/run-" + which, shell=shell)
a.start(); a.walkthrough()
a.goto("m"); a.import_scan(XML1)
proxy_get(a.port, "http://localhost:18901/byname?a=1&b=2")
proxy_get(a.port, "http://127.0.0.2:18902/byaddr?id=7", "Cookie: sid=abc")
time.sleep(1)
a.snap("map after import+traffic")
a.goto("t"); a.key("Down", "M-f"); a.snap("traffic after finding")
a.goto("m"); a.key("Home"); a.snap("map with finding")
a.key(".", t=1.0); a.snap("map pivot with finding", rows=(0, 24)); a.key("Escape")
a.goto("f"); a.key("Escape"); a.click(30, 5); a.key("Delete"); a.key("y")
a.snap("findings after delete")
a.goto("m"); a.key("Home"); a.snap("map after delete")
a.key("Down"); a.key("Up", t=1.5); a.snap("map after delete + reselect")
a.goto("t"); a.key("Home"); a.key(".", t=1.0); a.snap("traffic pivot after delete", rows=(0, 24))
a.key("Escape"); a.key("C-q"); a.key("Enter", t=1.5)
a.dump()
print(a.d + "/out.txt")
