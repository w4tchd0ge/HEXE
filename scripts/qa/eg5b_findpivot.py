#!/usr/bin/env python3
"""EG5 re-check: does the Findings row's pivot menu ('.') carry the graph section (Related/Evidence)?
Classic shell, seed traffic, Create finding from a Proxy row, Findings tab, select F-1, '.'.
usage: EG5_QA=qa-eg5b eg5b_findpivot.py mine|ref"""
import os, sys, subprocess
os.environ.setdefault("EG5_QA", "qa-eg5b")
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from eg5_seed import *  # noqa

which = sys.argv[1]
sock = "eg5f" + which
a = App(MINE if which == "mine" else REF, sock, 19641, QA + "/fp-" + which, shell="classic", cols=200, rows=50)
a.start(); a.walkthrough()
seed(a.port); time.sleep(1.5)
D = os.path.join(os.path.dirname(os.path.abspath(__file__)), "eg5_drive.py")


def drive(*ops):
    return subprocess.run(["python3", D, sock] + list(ops), capture_output=True, text=True).stdout


drive("f: Proxy ", "s:1", "f:/other?id=1", "s:1", "k:M-f", "s:1.5")
out = drive("f: Findings ", "s:1.5", "f:F-1    Info", "s:0.8", "k:.", "s:2.5")
print("\n".join(l[:90] for l in out.splitlines() if "┃" in l or "Pivot" in l)[:3000])
a.key("Escape"); a.key("C-q"); a.key("Enter", t=1.5); a.kill()
