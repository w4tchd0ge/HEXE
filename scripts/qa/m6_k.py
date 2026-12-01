#!/usr/bin/env python3
"""M6 QA driver for tmux session `qa`. Args are steps: `c:X:Y` click, `d:X:Y` double click, `h:X:Y` hover (motion),
`k:KEY` tmux key name, `t:TEXT` literal text, `r:COLSxROWS` resize, `s:SECS` sleep, `p` print screen, `p:LABEL`."""
import subprocess, sys, time
def tm(*a): return subprocess.run(["tmux", *a], capture_output=True, text=True).stdout
def raw(s): subprocess.run(["tmux", "send-keys", "-t", "qa", "-l", s])
for st in sys.argv[1:]:
    p = st.split(":", 2)
    if p[0] == "c": raw("\x1b[<0;%s;%sM\x1b[<0;%s;%sm" % (p[1], p[2], p[1], p[2])); time.sleep(.3)
    elif p[0] == "x": raw("\x1b[<2;%s;%sM\x1b[<2;%s;%sm" % (p[1], p[2], p[1], p[2])); time.sleep(.3)
    elif p[0] == "d":
        for _ in range(2): raw("\x1b[<0;%s;%sM\x1b[<0;%s;%sm" % (p[1], p[2], p[1], p[2]))
        time.sleep(.3)
    elif p[0] == "h": raw("\x1b[<35;%s;%sM" % (p[1], p[2])); time.sleep(.3)
    elif p[0] == "k": subprocess.run(["tmux", "send-keys", "-t", "qa", p[1]]); time.sleep(.3)
    elif p[0] == "t": raw(st[2:]); time.sleep(.3)
    elif p[0] == "r":
        c, r = p[1].split("x"); subprocess.run(["tmux", "resize-window", "-t", "qa", "-x", c, "-y", r]); time.sleep(.6)
    elif p[0] == "s": time.sleep(float(p[1]))
    elif p[0] == "p":
        print("=====", p[1] if len(p) > 1 else "")
        print("\n".join(l.rstrip() for l in tm("capture-pane", "-p", "-t", "qa").splitlines()))
