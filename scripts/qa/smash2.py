import sys, subprocess, re, time, os
sys.path.insert(0, "/home/user/HEXE/.claude/worktrees/agent-a22252501133982ef/scripts/qa")
from smash_lib import *

srv = subprocess.Popen(["python3", "-m", "http.server", "18931", "--bind", "127.0.0.1"], cwd="/home/user/HEXE/.claude/worktrees/agent-a22252501133982ef/target/a6tmp", stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
time.sleep(1)
h = H()
port = re.search(r"127\.0\.0\.1:(\d+)", h.screen()).group(1)
for i in range(6):
    subprocess.run(["curl", "-s", "-o", "/dev/null", "-x", "http://127.0.0.1:" + port, "http://127.0.0.1:18931/?q=%d" % i], timeout=10)
h.pump(1)
# select first row in history & ctrl+r
h.send(b"j", 0.3)
h.send(b"\x12", 0.8)
print(h.screen())
srv.kill()
h.close()
