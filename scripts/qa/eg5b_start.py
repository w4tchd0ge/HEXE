#!/usr/bin/env python3
"""EG5 re-check: start a session (own project or `--example`) and leave it running for eg5_drive.py.
Scratch under target/qa-eg5b (EG5_QA). usage:
  EG5_QA=qa-eg5b eg5b_start.py <sock> <port> <shell> [cols rows] [--example] [--seed] [--scan A|B] [--cfg extra]"""
import sys, os
os.environ.setdefault("EG5_QA", "qa-eg5b")
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from eg5_seed import *  # noqa

sock, port, shell = sys.argv[1], int(sys.argv[2]), sys.argv[3]
args = sys.argv[4:]
cols, rows = 160, 45
if len(args) >= 2 and args[0].isdigit():
    cols, rows = int(args[0]), int(args[1])
extra = ""
if "--cfg" in args:
    extra = args[args.index("--cfg") + 1].replace("\\n", "\n")
a = App(MINE, sock, port, QA + "/s-" + sock, shell=shell, cols=cols, rows=rows, extra_cfg=extra)
if "--example" in args:
    cmd = "env -u DISPLAY HEXE_KEYCHAIN=memory XDG_STATE_HOME=%s/state %s --config-dir %s/cfg --data-dir %s/data --log-dir %s/log --example" % (
        a.d, a.bin, a.d, a.d, a.d)
    a.tm("new-session", "-d", "-s", "qa", "-x", str(cols), "-y", str(rows), cmd)
    time.sleep(4)
else:
    a.start()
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
