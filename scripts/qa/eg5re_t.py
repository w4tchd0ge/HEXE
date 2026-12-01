#!/usr/bin/env python3
"""EG5b re-check: tiny driver for a harness tmux session.
usage: eg5re_t.py <sock> op [op ...]; ops: c:X,Y (left click) r:X,Y (right click) k:KEY (tmux key)
  t:TEXT (literal) s (print screen) s:A-B (print rows A..B) w:SECS (wait)"""
import subprocess, sys, time

sock = sys.argv[1]


def tm(*a):
    return subprocess.run(("tmux", "-L", sock) + a, capture_output=True, text=True).stdout


for op in sys.argv[2:]:
    kind, _, arg = op.partition(":")
    if kind in ("c", "r"):
        x, y = arg.split(",")
        b = 0 if kind == "c" else 2
        tm("send-keys", "-t", "qa", "-l", "\x1b[<%d;%s;%sM\x1b[<%d;%s;%sm" % (b, x, y, b, x, y))
        time.sleep(0.9)
    elif kind == "k":
        tm("send-keys", "-t", "qa", arg)
        time.sleep(0.6)
    elif kind == "t":
        tm("send-keys", "-t", "qa", "-l", arg)
        time.sleep(0.5)
    elif kind == "w":
        time.sleep(float(arg))
    elif kind == "s":
        lines = tm("capture-pane", "-p", "-t", "qa").splitlines()
        if arg:
            a, b = (int(v) for v in arg.split("-"))
            lines = lines[a - 1:b]
        print("\n".join(l.rstrip() for l in lines))
        print("-----")
