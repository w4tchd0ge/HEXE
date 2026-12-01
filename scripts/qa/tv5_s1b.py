"""TV5 s1b: demo plugin lifecycle through the row's right-click menu. usage: tv5_s1b.py NAME (lens shell, on Extensions)"""
import sys, time
sys.path.insert(0, __file__.rsplit("/", 1)[0])
from tv5lib import *
a = App.__new__(App); a.sock = "tv5" + sys.argv[1]; a.d = SCR + "/" + sys.argv[1]; a.bin = BIN
def row_y(name):
    for i, l in enumerate(a.screen().splitlines()):
        m = l[:54].rstrip()
        if m.endswith(" " + name.strip()) and ("ENABLED" in m or "DISABLED" in m): return i + 1
def tab():
    a.key("C-g", t=0.5); s = a.screen(); a.key("Escape", t=0.4); return "Hosts seen" in s
def menu_click(item):
    a.click(20, row_y("Demo"), 2)
    f = a.find(item)
    if not f: print("   menu item not found", item); a.key("Escape"); return
    a.click(f[0] + 2, f[1], 0, t=0.5)
    print("%-18s tab=%s toast=%s" % (item, tab(), a.screen().rstrip().splitlines()[-1][-60:].strip()))
a.click(20, row_y("Demo"), 0)
for it in ("Disable plugin", "Enable plugin", "Reload plugin", "Unload plugin"):
    menu_click(it)
    if it == "Unload plugin":
        a.key("l", t=2); print("load tab=", tab())
