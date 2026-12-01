#!/usr/bin/env python3
"""P0.2 QA helpers: drive hexe inside tmux (throwaway dirs under /tmp/p02)."""
import subprocess, time
W = "/home/user/HEXE/.claude/worktrees/selection-actions"
BIN = W + "/target/debug/hexe"
B = "/tmp/p02"
S = "p02"


def sh(*a):
    return subprocess.run(a, capture_output=True, text=True, errors="replace").stdout


def start(cols=120, rows=40, project=B + "/proj", extra=""):
    sh("tmux", "kill-session", "-t", S)
    cmd = (f"XDG_STATE_HOME={B}/state {BIN} --config-dir {B}/cfg --data-dir {B}/data --log-dir {B}/log "
           f"--project {project} {extra} 2>{B}/stderr.txt; echo EXIT=$? >> {B}/exit.txt")
    sh("tmux", "new-session", "-d", "-s", S, "-x", str(cols), "-y", str(rows), cmd)
    time.sleep(2.5)
    resize(cols, rows)
    for _ in range(3):
        if "walkthrough" in scr() or "Your terminal" in scr():
            keys("Escape")
    time.sleep(0.5)


def keys(*ks, d=0.25):
    for k in ks:
        sh("tmux", "send-keys", "-t", S, k)
        time.sleep(d)


def lit(s, d=0.2):
    sh("tmux", "send-keys", "-t", S, "-l", s)
    time.sleep(d)


def scr():
    return sh("tmux", "capture-pane", "-p", "-t", S)


def resize(c, r):
    sh("tmux", "resize-window", "-t", S, "-x", str(c), "-y", str(r))
    time.sleep(0.6)


def click(x, y, d=0.3):
    lit(f"\x1b[<0;{x};{y}M", 0.05)
    lit(f"\x1b[<0;{x};{y}m", d)


def find(txt):
    for i, l in enumerate(scr().split("\n")):
        j = l.find(txt)
        if j >= 0:
            return (j + 1, i + 1)


def alive():
    return S in sh("tmux", "ls")


def stop():
    sh("tmux", "kill-session", "-t", S)


def palette(txt):
    keys("C-p")
    lit(txt)
    keys("Enter", d=0.6)


def box():
    """Screen lines holding popup frame glyphs."""
    return "\n".join(l for l in scr().split("\n") if "┃" in l or "┏" in l or "┗" in l)


def cast_curl(curl, log=B + "/echo1.log", wait=1.5):
    """Open a new Recast tab from a pasted curl command, cast it, return the bytes the log got."""
    n = len(open(log, "rb").read()) if __import__("os").path.exists(log) else 0
    palette("Go to Recast")
    keys("C-n")
    click(10, 5)
    sh("tmux", "set-buffer", curl)
    sh("tmux", "paste-buffer", "-p", "-t", S)
    time.sleep(0.5)
    click(4, 2, wait)
    return open(log, "rb").read()[n:].decode("latin1")


def last_req(log=B + "/echo1.log"):
    d = open(log, "rb").read().split(b"=====\n")
    return d[-1].decode("latin1") if d else ""
