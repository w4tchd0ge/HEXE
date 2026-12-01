#!/usr/bin/env python3
"""EG5b real-app test: start a session with every XDG dir in scratch and leave it running.
usage: eg5c_start.py <sock> <port> <shell> [cols rows] [--example] [--seed] [--scan A|B] [--keymap file]
       [--cfg extra] [--reuse]   (--reuse keeps the scratch dir: reopen the same project)"""
import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from eg5clib import *  # noqa

sock, port, shell = sys.argv[1], int(sys.argv[2]), sys.argv[3]
args = sys.argv[4:]
cols, rows = 160, 45
if len(args) >= 2 and args[0].isdigit():
    cols, rows = int(args[0]), int(args[1])
extra = args[args.index("--cfg") + 1].replace("\\n", "\n") if "--cfg" in args else ""
km = open(args[args.index("--keymap") + 1]).read() if "--keymap" in args else None
a = CApp(MINE, sock, port, QA + "/s-" + sock, shell=shell, cols=cols, rows=rows, extra_cfg=extra,
         keymap=km, fresh="--reuse" not in args)
a.start(example="--example" in args)
if "--reuse" not in args:
    a.walkthrough()
if "--scan" in args:
    which = SCAN_A if args[args.index("--scan") + 1] == "A" else SCAN_B
    if shell == "lens":
        a.goto("m")
        a.import_scan(which)
    else:
        classic_import(a, which)
        a.key("Escape")
if "--seed" in args:
    seed(port)
    time.sleep(1.5)
print(a.d)
