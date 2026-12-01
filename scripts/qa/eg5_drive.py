#!/usr/bin/env python3
"""Drive a running harness session interactively.
usage: eg5_drive.py <sock> op [op ...]   then prints the screen (blank rows dropped)
ops: k:<tmux key>  t:<literal text>  c:x,y  r:x,y (right click)  d:x,y (double click)
     w:x,y,up|down (wheel)  p:x,y / u:x,y (press / release)  s:<secs>  f:<needle> (click on text)
     F:<needle> (double-click on text)   R:<needle> (right-click on text)"""
import sys, time, subprocess
sock = sys.argv[1]


def tm(*a):
    return subprocess.run(["tmux", "-L", sock, *a], capture_output=True, text=True)


def lit(s):
    tm("send-keys", "-t", "qa", "-l", s)


def screen():
    return tm("capture-pane", "-p", "-t", "qa").stdout


def at(needle):
    for y, line in enumerate(screen().splitlines()):
        i = line.find(needle)
        if i >= 0:
            return i + 1, y + 1
    print("!! not found:", needle)
    return None


def clk(x, y, b=0):
    lit("\x1b[<%d;%d;%dM\x1b[<%d;%d;%dm" % (b, x, y, b, x, y))


for op in sys.argv[2:]:
    kind, _, arg = op.partition(":")
    if kind == "k":
        tm("send-keys", "-t", "qa", arg)
    elif kind == "t":
        lit(arg)
    elif kind in "crdpuw":
        parts = arg.split(",")
        x, y = int(parts[0]), int(parts[1])
        if kind == "c":
            clk(x, y)
        elif kind == "r":
            clk(x, y, 2)
        elif kind == "d":
            clk(x, y); time.sleep(0.05); clk(x, y)
        elif kind == "p":
            lit("\x1b[<0;%d;%dM" % (x, y))
        elif kind == "u":
            lit("\x1b[<0;%d;%dm" % (x, y))
        elif kind == "w":
            lit("\x1b[<%d;%d;%dM" % (64 if parts[2] == "up" else 65, x, y))
    elif kind in "fFR":
        p = at(arg)
        if p:
            if kind == "f":
                clk(*p)
            elif kind == "R":
                clk(p[0], p[1], 2)
            else:
                clk(*p); time.sleep(0.05); clk(*p)
    elif kind == "s":
        time.sleep(float(arg))
        continue
    time.sleep(0.5)
time.sleep(0.3)
for line in screen().splitlines():
    if line.replace("│", " ").strip():
        print(line.rstrip())
