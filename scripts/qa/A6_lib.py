#!/usr/bin/env python3
"""A6 hands-on harness: real hexe in a pty with a scripted fake terminal."""
import os, pty, select, time, re, fcntl, termios, struct, signal, tempfile, socket
W = os.path.abspath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", ".."))
B = os.environ.get("HEXE_BIN", W + "/target/debug/hexe")
def port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p
class T:
    def __init__(s, env=None, rows=30, cols=100, extra_cfg="", args=()):
        os.makedirs(W + "/target/a6tmp", exist_ok=True)
        s.d = tempfile.mkdtemp(prefix="a6q", dir=W + "/target/a6tmp")
        os.makedirs(s.d + "/cfg")
        open(s.d + "/cfg/config.toml", "w").write('[startup]\nwalkthrough_seen = true\n[proxy]\nlisten = "127.0.0.1:%d"\n%s' % (port(), extra_cfg))
        e = dict(os.environ, TERM="xterm-256color", COLORTERM="truecolor", HOME=s.d)
        e.pop("NO_COLOR", None); e.pop("COLORFGBG", None); e.pop("TMUX", None); e.update(env or {})
        cmd = [B, "--log-dir", s.d + "/log", "--config-dir", s.d + "/cfg", "--data-dir", s.d + "/data", "--project", s.d + "/proj"] + list(args)
        s.t0 = time.time(); s.first = None; s.raw = b""
        s.pid, s.fd = pty.fork()
        if s.pid == 0:
            os.execve(cmd[0], cmd, e)
        fcntl.ioctl(s.fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))
        s.alive = True
    def pump(s, t=.3, on=None):
        end = time.time() + t; out = b""
        while time.time() < end:
            if select.select([s.fd], [], [], .01)[0]:
                try: o = os.read(s.fd, 65536)
                except OSError: s.alive = False; break
                if not o: s.alive = False; break
                if s.first is None and b"\x1b[?1049h" in s.raw + o and len(s.raw + o) > 800: s.first = time.time() - s.t0
                s.raw += o; out += o
                if on: on(s, o)
        return out
    def send(s, b, t=.1, on=None): os.write(s.fd, b); return s.pump(t, on)
    def wait(s, t=3):
        end = time.time() + t
        while time.time() < end:
            r, st = os.waitpid(s.pid, os.WNOHANG)
            if r: return st
            s.pump(.05)
        return None
    def kill(s):
        try: os.kill(s.pid, 9); os.waitpid(s.pid, 0)
        except Exception: pass
    def rss(s):
        try: return int(re.search(r"VmRSS:\s+(\d+)", open("/proc/%d/status" % s.pid).read()).group(1))
        except Exception: return -1
    def text(s):
        return re.sub(rb"\x1b\[[0-9;?<>=:]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(\x07|\x1b\\)", b"", s.raw).decode("utf8", "replace")
Q = {"kbd": b"\x1b[?u", "osc11": b"\x1b]11;?", "da1": b"\x1b[c", "gfx": b"\x1b_G"}
def seen_queries(raw): return {k: v in raw for k, v in Q.items()}
def answer(kbd=True, osc=b"\x1b]11;rgb:ffff/ffff/ffff\x1b\\", da1=True):
    def f(t, o):
        if Q["kbd"] in o and kbd: os.write(t.fd, b"\x1b[?0u")
        if Q["osc11"] in o and osc: os.write(t.fd, osc)
        if Q["da1"] in o and da1: os.write(t.fd, b"\x1b[?62;c")
    return f
