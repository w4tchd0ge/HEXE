import subprocess, time, random, sys
sock, n = sys.argv[1], int(sys.argv[2])
random.seed(int(sys.argv[3]) if len(sys.argv) > 3 else 1)
seq = ""
last = None
for i in range(n):
    y = random.randint(4, 14)
    last = y
    seq += "\x1b[<0;6;%dM\x1b[<0;6;%dm" % (y, y)
subprocess.run(["tmux", "-L", sock, "send-keys", "-t", "qa", "-l", seq])
time.sleep(2)
print("last y =", last)
scr = subprocess.run(["tmux", "-L", sock, "capture-pane", "-p", "-t", "qa"], capture_output=True, text=True).stdout.splitlines()
print(scr[2][:100] if False else "\n".join(l[:100] for l in scr[1:6]))
print(scr[-1][:120])
