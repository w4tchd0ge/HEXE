"""tv5_vdrag.py NAME X Y0 Y1 : left-drag down/up column X from Y0 to Y1"""
import sys, time, subprocess
n, x, y0, y1 = sys.argv[1], int(sys.argv[2]), int(sys.argv[3]), int(sys.argv[4])
def tm(s): subprocess.run(["tmux", "-L", "tv5" + n, "send-keys", "-t", "qa", "-l", s]); time.sleep(0.08)
tm("\x1b[<0;%d;%dM" % (x, y0))
st = 1 if y1 > y0 else -1
for y in range(y0 + st, y1 + st, st): tm("\x1b[<32;%d;%dM" % (x, y))
tm("\x1b[<0;%d;%dm" % (x, y1)); time.sleep(0.6)
