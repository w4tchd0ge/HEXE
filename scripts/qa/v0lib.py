#!/usr/bin/env python3
"""V0 (projects) QA helpers. Import: exec(open('scripts/qa/v0lib.py').read()).
Everything lives under target/qa/v0 (HOME, TMPDIR, data/config/log dirs)."""
import os, sys, pty, select, fcntl, termios, struct, signal, re, time, subprocess, shutil

ROOT = os.path.abspath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", ".."))
BIN = os.environ.get("HEXE_BIN") or os.path.join(ROOT, "target", "debug", "hexe")
QA = os.path.join(ROOT, "target", "qa", "v0")
ENV = dict(os.environ, HOME=QA + "/home", TMPDIR=QA + "/tmp", XDG_STATE_HOME=QA + "/state",
           XDG_CONFIG_HOME=QA + "/cfg", XDG_DATA_HOME=QA + "/data", TERM="xterm-256color")
DATA, CFG, LOG = QA + "/data1", QA + "/cfg1", QA + "/log1"
BASE = ["--data-dir", DATA, "--config-dir", CFG, "--log-dir", LOG]

def reset():
    shutil.rmtree(QA, ignore_errors=True)
    for d in ("home", "tmp"): os.makedirs(QA + "/" + d)

def cli(*args, base=True, timeout=15):
    r = subprocess.run([BIN] + (BASE if base else []) + list(args), env=ENV, capture_output=True, text=True, timeout=timeout)
    return r.returncode, r.stdout, r.stderr

def check(name, ok, info=""):
    print(("PASS " if ok else "FAIL ") + name + ((" :: " + str(info)) if (info and not ok) or os.environ.get("V") else ""))

_sv = sys.argv; sys.argv = ["pty_drive", "lib"]
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "pty_drive.py")).read().split("class Sess")[0])
sys.argv = _sv

def winsize(fd, r, c): fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", r, c, 0, 0))

class S:
    """A hexe in a pty."""
    def __init__(s, args=(), r=40, c=120, base=True, env=None):
        e = dict(ENV); e.update(env or {})
        s.pid, s.fd = pty.fork()
        if s.pid == 0:
            os.execve(BIN, [BIN] + (BASE if base else []) + list(args), e)
        s.r, s.c = r, c; winsize(s.fd, r, c); s.scr = Screen(r, c); s.raw = b""; s.dead = False
        s.pump(.5); s.kbd()
        s.pump(1.0)
    def kbd(s):
        if b"\x1b[?u" in s.raw:
            os.write(s.fd, b"\x1b[?0u\x1b[?62c")
    def pump(s, t=.3):
        out = b""; end = time.time() + t
        while time.time() < end:
            if select.select([s.fd], [], [], 0.05)[0]:
                try: d = os.read(s.fd, 65536)
                except OSError: break
                if not d: break
                out += d
        s.raw += out; s.scr.feed(out); return out
    def send(s, b, t=.25):
        if isinstance(b, str): b = b.encode()
        os.write(s.fd, b); return s.pump(t)
    def resize(s, r, c):
        s.r, s.c = r, c; winsize(s.fd, r, c); os.kill(s.pid, signal.SIGWINCH); s.scr.resize(r, c); s.pump(.5)
    def text(s): return s.scr.text()
    def click(s, x, y, t=.3):
        s.send(b"\x1b[<0;%d;%dM" % (x, y), .05); s.send(b"\x1b[<0;%d;%dm" % (x, y), t)
    def wheel(s, x, y, up=True): s.send(b"\x1b[<%d;%d;%dM" % (64 if up else 65, x, y), .2)
    def alive(s):
        if s.dead: return False
        p, st = os.waitpid(s.pid, os.WNOHANG)
        if p: s.dead = True; s.status = st
        return not p
    def wait(s, t=4):
        end = time.time() + t
        while time.time() < end:
            s.pump(.1)
            if not s.alive(): return s.status
        return "HUNG"
    def quit(s):
        s.send(b"\x11", .3); s.send(b"\r", .5); return s.wait(3)
    def kill(s, sig=9):
        try: os.kill(s.pid, sig)
        except OSError: pass
        if not s.dead:
            try: os.waitpid(s.pid, 0)
            except OSError: pass
            s.dead = True
    def palette(s, q):
        s.send(b"\x10", .3)  # ctrl+p
        s.send(q, .4)
    def grep(s, pat): return [l for l in s.text().splitlines() if re.search(pat, l)]

def ptyrun(args, wait_s=3, base=True, env=None, r=40, c=120):
    """Run hexe in a pty, expect it to exit by itself (refusal); return (status, plain text)."""
    s = S(args, r, c, base, env); st = s.wait(wait_s)
    t = re.sub(r"\x1b\[[0-9;?<>=]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(\x07|\x1b\\)", "", s.raw.decode("utf8", "replace"))
    if st == "HUNG": s.kill(9)
    return st, t
