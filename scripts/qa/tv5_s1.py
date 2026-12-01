"""TV5 s1: lifecycle of the demo plugin by key, row menu, palette. usage: tv5_s1.py NAME  (app 'NAME' already on Extensions, demo row selected)"""
import sys, time
sys.path.insert(0, __file__.rsplit("/", 1)[0])
from tv5lib import *
a = App.__new__(App); a.sock = "tv5" + sys.argv[1]; a.d = SCR + "/" + sys.argv[1]; a.bin = BIN

def last():
    return a.screen().rstrip().splitlines()[-1]
def inmenu(name="Hosts seen"):
    a.key("C-g", t=0.5); s = a.screen(); a.key("Escape", t=0.4)
    return name in s
def rep(label):
    sc = a.screen().splitlines()
    rows = " / ".join(l[2:14].strip() + ":" + l[2:60].split()[-1] for l in sc[2:6] if "ENABLED" in l or "DISABLED" in l or "FAULTED" in l)
    print("%-26s toast=%-60s rows=%s tab=%s" % (label, last()[-70:].strip(), rows, inmenu()))

for k, n in (("d", "disable"), ("e", "enable"), ("r", "reload"), ("x", "unload")):
    a.key(k, t=0.4); rep("key " + n)
    if k == "x":
        a.key("l", t=2.0); rep("key load")
# palette
for cmd in ("Disable plugin", "Enable plugin", "Reload plugin", "Unload plugin", "Load plugins"):
    a.key("C-p", t=0.4); a.text(cmd); a.key("Enter", t=0.5); rep("palette " + cmd)
