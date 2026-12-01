#!/usr/bin/env python3
"""J2 hands-on helpers: drive the real hexe in tmux with a throwaway config dir."""
import os, subprocess, time, shutil, sys
ROOT = os.path.abspath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", ".."))
BIN = ROOT + "/target/debug/hexe"
SEED = (b"# my keymap header\r\n[global]\r\n# quit stays\r\n\"app.quit\" = [\"ctrl+q\"]\r\n\r\n"
        b"[repeater]\r\n# old section\r\n\"repeater.send\" = \"f9\"\r\n")
def sh(*a): return subprocess.run(a, capture_output=True, text=True).stdout
class H:
    def __init__(s, cols=80, rows=24, seed=SEED, name="j2", d=None):
        s.n = name; s.d = d or (ROOT + "/target/j2_" + name)
        shutil.rmtree(s.d, ignore_errors=True); os.makedirs(s.d + "/cfg"); os.makedirs(s.d + "/data")
        open(s.d + "/cfg/config.toml", "w").write("[startup]\nwalkthrough_seen = true\n")
        if seed is not None: open(s.d + "/cfg/keymap.toml", "wb").write(seed)
        s.kp = s.d + "/cfg/keymap.toml"
        subprocess.run(["tmux", "kill-session", "-t", name], capture_output=True)
        subprocess.run(["tmux", "new-session", "-d", "-s", name, "-x", str(cols), "-y", str(rows),
          f"{BIN} --config-dir {s.d}/cfg --data-dir {s.d}/data --log-dir {s.d}/log --temp 2>{s.d}/err; echo EXIT $? >{s.d}/exit; sleep 30"])
        time.sleep(2.0)
    def keys(s, *k, t=.35):
        for x in k: subprocess.run(["tmux", "send-keys", "-t", s.n, x]); time.sleep(t)
    def lit(s, x, t=.35): subprocess.run(["tmux", "send-keys", "-t", s.n, "-l", x]); time.sleep(t)
    def scr(s): return sh("tmux", "capture-pane", "-p", "-t", s.n)
    def show(s, title=""): print(f"--- {title}\n{s.scr()}")
    def click(s, x, y, t=.35):
        s.lit(f"\x1b[<0;{x};{y}M", .05); s.lit(f"\x1b[<0;{x};{y}m", t)
    def resize(s, c, r): subprocess.run(["tmux", "resize-window", "-t", s.n, "-x", str(c), "-y", str(r)]); time.sleep(.5)
    def kp_text(s): return open(s.kp, "rb").read()
    def alive(s): return not os.path.exists(s.d + "/exit")
    def close(s): subprocess.run(["tmux", "kill-session", "-t", s.n], capture_output=True)
