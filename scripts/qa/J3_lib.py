"""J3 helpers: drive hexe inside a private tmux server (-L j3), capture OSC 52."""
import os, re, shlex, subprocess, time, base64

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
BIN = os.path.join(ROOT, "target", "debug", "hexe")
W = os.path.join(ROOT, "qa-tmp")
RAW = os.path.join(W, "raw.out")


def tm(*a):
    return subprocess.run(["tmux", "-L", "j3", *a], capture_output=True, text=True).stdout


def start(cols, rows, args=(), cfg=None, data=None, env=None):
    tm("kill-server")
    if os.path.exists(RAW):
        os.remove(RAW)
    cfg = cfg or os.path.join(W, "cfg")
    data = data or os.path.join(W, "data")
    e = "".join(f"{k}={v} " for k, v in (env or {}).items())
    cmd = f"{e}{BIN} --config-dir {shlex.quote(cfg)} --data-dir {shlex.quote(data)} {' '.join(args)}; sleep 30"
    tm("new-session", "-d", "-s", "j", "-x", str(cols), "-y", str(rows), cmd)
    tm("pipe-pane", "-t", "j", f"cat >> {RAW}")
    time.sleep(2.5)


def screen():
    return tm("capture-pane", "-p", "-t", "j")


def keys(*k, wait=0.4):
    tm("send-keys", "-t", "j", *k)
    time.sleep(wait)


def lit(s, wait=0.4):
    tm("send-keys", "-t", "j", "-l", s)
    time.sleep(wait)


def click(x, y, wait=0.4):
    lit(f"\x1b[<0;{x};{y}M", 0.1)
    lit(f"\x1b[<0;{x};{y}m", wait)


def find(text):
    """(col,row) 1-based of the first occurrence of text on screen."""
    for i, ln in enumerate(screen().split("\n")):
        j = ln.find(text)
        if j >= 0:
            return j + 1, i + 1
    return None


def osc52():
    if not os.path.exists(RAW):
        return []
    b = open(RAW, "rb").read().decode("utf8", "replace")
    out = []
    for m in re.finditer(r"\x1b\]52;[a-z]*;([A-Za-z0-9+/=]*)(?:\x07|\x1b\\)", b):
        out.append(base64.b64decode(m.group(1)).decode("utf8", "replace"))
    return out


def stop():
    tm("kill-server")
