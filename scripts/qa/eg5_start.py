#!/usr/bin/env python3
"""EG5: start a session and leave it running for eg5_drive.py.
usage: eg5_start.py <sock> <port> <shell> [cols rows] [--seed] [--scan A|B] [--bin ref] [--keep] [--cfg extra]"""
import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from eg5_seed import *  # noqa

sock, port, shell = sys.argv[1], int(sys.argv[2]), sys.argv[3]
args = sys.argv[4:]
cols, rows = 160, 45
if len(args) >= 2 and args[0].isdigit():
    cols, rows = int(args[0]), int(args[1])
binary = REF if "--bin" in args and args[args.index("--bin") + 1] == "ref" else MINE
extra = ""
if "--cfg" in args:
    extra = args[args.index("--cfg") + 1].replace("\\n", "\n")
a = App(binary, sock, port, QA + "/s-" + sock, shell=shell, cols=cols, rows=rows,
        fresh="--keep" not in args, extra_cfg=extra)
a.start(); a.walkthrough()
if "--scan" in args:
    if shell == "lens":
        a.goto("m")
    else:
        classic_import(a, SCAN_A if args[args.index("--scan") + 1] == "A" else SCAN_B)
        a.key("Escape")
    if shell == "lens":
        a.import_scan(SCAN_A if args[args.index("--scan") + 1] == "A" else SCAN_B)
if "--seed" in args:
    seed(port)
    time.sleep(1.5)
print(a.d)
