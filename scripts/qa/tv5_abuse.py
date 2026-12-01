"""tv5_abuse.py NAME PROXYPORT TARGETPORT N : N rapid lifecycle/switch/resize/traffic operations; prints RSS before/after, liveness"""
import sys, time, random, subprocess, os
n, pp, tp, cnt = sys.argv[1], sys.argv[2], sys.argv[3], int(sys.argv[4])
random.seed(7)
sock = "tv5" + n
def tm(*a): return subprocess.run(["tmux", "-L", sock, *a], capture_output=True, text=True)
def send(*k): tm("send-keys", "-t", "qa", *k)
def text(s): tm("send-keys", "-t", "qa", "-l", s)
def rss():
    r = subprocess.run(["pgrep", "-f", "tv5.*|hexe .*--config-dir .*/%s/cfg" % n], capture_output=True, text=True)
    out = []
    for p in r.stdout.split():
        try:
            if open("/proc/%s/comm" % p).read().strip() == "hexe":
                out.append(int(open("/proc/%s/statm" % p).read().split()[1]) * 4 // 1024)
        except OSError: pass
    return out
print("rss MB before:", rss())
sizes = [(120, 40), (80, 24), (60, 16), (20, 8), (160, 45), (300, 80), (40, 12)]
ops = []
def o_key(k): return lambda: send(k)
def o_pal(c): return lambda: (send("C-p"), time.sleep(0.05), text(c), send("Enter"))
def o_size(): return lambda: tm("resize-window", "-t", "qa", "-x", str(random.choice(sizes)[0]), "-y", str(random.choice(sizes)[1]))
def o_traf(): return lambda: subprocess.Popen(["curl", "-s", "-m", "3", "-x", "http://127.0.0.1:" + pp, "-H", "Host: ab%d.test" % random.randint(1, 99), "http://127.0.0.1:%s/x" % tp], stdout=subprocess.DEVNULL)
pool = [o_pal("Go to Extens")] * 3 + [o_key(k) for k in ("l", "l", "d", "e", "r", "x", "M-.", "M-,", "Escape")] * 2 + \
       [o_pal(c) for c in ("Reload plugin", "Disable plugin", "Enable plugin", "Unload plugin", "Load plugins", "Go to Hosts", "Plugin actions")] + [o_size(), o_size(), o_traf(), o_traf()]
for i in range(cnt):
    random.choice(pool)()
    time.sleep(random.choice([0.02, 0.05, 0.1, 0.2]))
tm("resize-window", "-t", "qa", "-x", "120", "-y", "40")
time.sleep(3)
send("Escape"); time.sleep(0.5)
print("alive:", tm("has-session", "-t", "qa").returncode == 0)
print("rss MB after:", rss())
print(tm("capture-pane", "-p", "-t", "qa").stdout)
