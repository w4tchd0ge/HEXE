#!/usr/bin/env python3
"""EG5 tutorial: replay the Map chapter after a run that left the card focused; is step 2's
start state (host selected + collapsed, tree focused) restored? usage: eg5_tut_replay.py mine|ref"""
import sys, os, subprocess
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from eg5lib import *  # noqa

which = sys.argv[1]
sock = "eg5u" + which
a = App(MINE if which == "mine" else REF, sock, 19507, QA + "/tut-" + which, shell="lens", cols=120, rows=40)
a.start(); a.walkthrough()
D = os.path.join(os.path.dirname(os.path.abspath(__file__)), "eg5_drive.py")


def drive(*ops):
    return subprocess.run(["python3", D, sock] + list(ops), capture_output=True, text=True).stdout


def card():
    s = a.screen()
    return [l for l in s.splitlines() if "Tutorial ·" in l or "┃ " in l][:3]


drive("k:C-S-p", "t:start the tutorial", "k:Enter", "s:3", "k:Enter", "s:8")
drive("k:Escape", "s:1", "k:C-g", "k:m", "s:1.5", "k:Home", "k:Right", "s:0.5", "k:Down", "k:Right", "s:0.5")
p = find(a, "cart  POST")
a.click(p[0], p[1], t=1.0)
drive("k:Enter", "s:1.5", "k:C-g", "k:t", "s:1")
print("run1 at card:", card())
drive("k:Escape", "s:1", "k:C-S-p", "t:reset tutorial progress", "k:Enter", "s:1", "f:[ Forget ]", "s:1",
      "k:C-S-p", "t:start the tutorial", "k:Enter", "s:3")
drive("f:[ Skip ]", "s:1.5", "f:[ Skip ]", "s:1.5", "f:[ Skip ]", "s:2", "f:[ Next ]", "s:1.5")
s = a.screen()
print("run2 step2:")
for l in s.splitlines()[:12]:
    print("  ", l[:120].rstrip())
a.key("C-q"); a.key("Enter", t=1.5); a.kill()
