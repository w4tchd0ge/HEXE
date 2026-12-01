"""tv5_drag.py NAME X0 Y X1 : left-drag along row Y from X0 to X1 in app NAME (SGR mouse)"""
import sys, time, subprocess
n, x0, y, x1 = sys.argv[1], int(sys.argv[2]), int(sys.argv[3]), int(sys.argv[4])
def tm(s): subprocess.run(["tmux", "-L", "tv5" + n, "send-keys", "-t", "qa", "-l", s]); time.sleep(0.08)
tm("\x1b[<0;%d;%dM" % (x0, y))
step = 1 if x1 > x0 else -1
for x in range(x0 + step, x1 + step, step):
    tm("\x1b[<32;%d;%dM" % (x, y))
tm("\x1b[<0;%d;%dm" % (x1, y))
time.sleep(0.6)
