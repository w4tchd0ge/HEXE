"""tv5_cycle.py NAME KEY N : press KEY N times, print the status-line left text each time (tab name) and whether the tab strip row fits"""
import sys, time, subprocess
n, key, cnt = sys.argv[1], sys.argv[2], int(sys.argv[3])
def scr(): return subprocess.run(["tmux","-L","tv5"+n,"capture-pane","-p","-t","qa"],capture_output=True,text=True).stdout.splitlines()
seen = []
for i in range(cnt):
    subprocess.run(["tmux","-L","tv5"+n,"send-keys","-t","qa",key]); time.sleep(0.25)
    s = scr()
    st = [l for l in s if "Intercept" in l][-1:] or [""]
    name = st[0].split("│")[0].strip()
    seen.append(name)
    print(i + 1, name, "|", s[0].strip()[:100])
