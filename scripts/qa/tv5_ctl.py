"""Tiny CLI: tv4_ctl.py <name> <cmd> [args]  (name = scratch dir / tmux socket suffix)
cmds: start <shell> <cols> <rows> <port> [keymap-file] | keys K.. | text S | click X Y [b] | dclick X Y | screen | resize C R | kill | alive
"""
import os, sys, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from tv5lib import *

name, cmd, args = sys.argv[1], sys.argv[2], sys.argv[3:]
a = App.__new__(App)
d = os.path.join(SCR, name)
a.sock = "tv5" + name
a.d = d
a.bin = BIN
if cmd == "start":
    shell, cols, rows, port = args[0], int(args[1]), int(args[2]), int(args[3])
    km = open(args[4]).read() if len(args) > 4 else None
    extra = os.environ.get("TV5_EXTRA", "").replace("\\n", "\n")
    a = App(name, shell=shell, rows=rows, cols=cols, port=port, keymap=km, extra_cfg=extra)
    a.start(3.5)
elif cmd == "restart":
    a.cols, a.rows = int(args[0]), int(args[1])
    a.project = d + "/proj"
    a.start(3.5)
elif cmd == "keys":
    for k in args:
        a.key(k, t=0.35)
elif cmd == "fast":
    a.tm("send-keys", "-t", "qa", *args)
    time.sleep(0.6)
elif cmd == "text":
    a.text(args[0])
elif cmd == "click":
    a.click(int(args[0]), int(args[1]), int(args[2]) if len(args) > 2 else 0)
elif cmd == "dclick":
    x, y = int(args[0]), int(args[1])
    a.tm("send-keys", "-t", "qa", "-l", "\x1b[<0;%d;%dM\x1b[<0;%d;%dm\x1b[<0;%d;%dM\x1b[<0;%d;%dm" % (x, y, x, y, x, y, x, y))
    time.sleep(0.8)
elif cmd == "wheel":
    x, y, up = int(args[0]), int(args[1]), args[2] == "up"
    a.tm("send-keys", "-t", "qa", "-l", ("\x1b[<%d;%d;%dM" % (64 if up else 65, x, y)) * int(args[3] if len(args) > 3 else 1))
    time.sleep(0.6)
elif cmd == "screen":
    print(a.screen())
elif cmd == "resize":
    a.resize(int(args[0]), int(args[1]))
elif cmd == "kill":
    a.kill()
elif cmd == "alive":
    print(a.alive())
if cmd not in ("screen", "kill", "alive", "start") or False:
    pass
if cmd in ("keys", "text", "click", "dclick", "wheel", "resize", "fast", "start", "restart"):
    print(a.screen())
if cmd in ("clicktext", "rclicktext", "dclicktext"):
    f = a.find(args[0])
    if not f:
        print("NOT FOUND", args[0])
    else:
        x, y = f[0] + 1 + int(args[1] if len(args) > 1 else 0), f[1]
        if cmd == "clicktext":
            a.click(x, y, 0)
        elif cmd == "rclicktext":
            a.click(x, y, 2)
        else:
            a.tm("send-keys", "-t", "qa", "-l", "\x1b[<0;%d;%dM\x1b[<0;%d;%dm\x1b[<0;%d;%dM\x1b[<0;%d;%dm" % (x, y, x, y, x, y, x, y))
            time.sleep(0.8)
        print(a.screen())
