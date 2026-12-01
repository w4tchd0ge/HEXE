#!/usr/bin/env python3
"""J1 helper: run hexe in a pty with a tiny VT screen emulator (no pyte available)."""
import os, pty, re, sys, time, select, fcntl, termios, struct, signal, unicodedata

ROOT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..")
BIN = os.environ.get("HEXE_BIN") or os.path.join(ROOT, "target", "debug", "hexe")
Q = os.path.abspath(os.path.join(ROOT, "target", "qa"))


class Screen:
    def __init__(s, rows, cols):
        s.resize(rows, cols); s.buf = b""

    def resize(s, rows, cols):
        s.rows, s.cols = rows, cols
        s.g = [[" "] * cols for _ in range(rows)]; s.r = s.c = 0

    def feed(s, data):
        t = (s.buf + data).decode("utf8", "replace"); s.buf = b""
        i = 0; n = len(t)
        while i < n:
            ch = t[i]
            if ch == "\x1b":
                m = re.compile(r"\x1b\[([0-9;:?<>=]*)([ -/]*)([@-~])").match(t, i)
                if m:
                    s.csi(m.group(1), m.group(3)); i = m.end(); continue
                if i + 1 < n and t[i + 1] in "]P_^":
                    e = t.find("\x07", i); e2 = t.find("\x1b\\", i)
                    ends = [x for x in (e, e2) if x >= 0]
                    if not ends: s.buf = t[i:].encode(); break
                    i = min(ends) + 1; continue
                if i + 1 >= n or t[i + 1] == "[": s.buf = t[i:].encode(); break
                i += 2; continue
            if ch == "\r": s.c = 0
            elif ch == "\n": s.r = min(s.r + 1, s.rows - 1)
            elif ch >= " ":
                w = 0 if unicodedata.combining(ch) else (2 if unicodedata.east_asian_width(ch) in "WF" else 1)
                if w and s.r < s.rows and s.c < s.cols:
                    s.g[s.r][s.c] = ch
                    if w == 2 and s.c + 1 < s.cols: s.g[s.r][s.c + 1] = ""
                    s.c += w
            i += 1

    def csi(s, p, f):
        a = [int(x) if x.isdigit() else 0 for x in re.split(r"[;]", p.lstrip("?<>="))] if p else []
        g = lambda k, d=1: (a[k] if len(a) > k and a[k] else d)
        if f in "Hf": s.r = min(g(0) - 1, s.rows - 1); s.c = min(g(1) - 1, s.cols - 1)
        elif f == "A": s.r = max(0, s.r - g(0))
        elif f == "B": s.r = min(s.rows - 1, s.r + g(0))
        elif f == "C": s.c = min(s.cols - 1, s.c + g(0))
        elif f == "D": s.c = max(0, s.c - g(0))
        elif f == "G": s.c = min(g(0) - 1, s.cols - 1)
        elif f == "d": s.r = min(g(0) - 1, s.rows - 1)
        elif f == "K":
            m = a[0] if a else 0
            rng = range(s.c, s.cols) if m == 0 else range(0, s.c + 1) if m == 1 else range(s.cols)
            for x in rng: s.g[s.r][x] = " "
        elif f == "J":
            m = a[0] if a else 0
            if m in (2, 3): s.g = [[" "] * s.cols for _ in range(s.rows)]
            elif m == 0:
                for x in range(s.c, s.cols): s.g[s.r][x] = " "
                for y in range(s.r + 1, s.rows): s.g[y] = [" "] * s.cols
        elif f == "X":
            for x in range(s.c, min(s.cols, s.c + g(0))): s.g[s.r][x] = " "

    def lines(s): return ["".join(r).rstrip() for r in s.g]
    def text(s): return "\n".join(s.lines())


class T:
    def __init__(s, rows=24, cols=80, env=None, args=None, home=None):
        home = home or os.path.join(Q, "home"); os.makedirs(home, exist_ok=True)
        tmp = os.path.join(Q, "tmp"); os.makedirs(tmp, exist_ok=True)
        s.home = home
        e = dict(os.environ, TERM="xterm-256color", HOME=home, TMPDIR=tmp,
                 XDG_CONFIG_HOME=os.path.join(home, "cfg"), XDG_DATA_HOME=os.path.join(home, "data"),
                 XDG_STATE_HOME=os.path.join(home, "state"), XDG_CACHE_HOME=os.path.join(home, "cache"))
        e.pop("TERM_PROGRAM", None)
        e.update(env or {})
        s.sc = Screen(rows, cols); s.raw = b""
        s.pid, s.fd = pty.fork()
        if s.pid == 0:
            os.execve(BIN, [BIN] + (args or []), e)
        s.size(rows, cols); s.pump(1.5)

    def size(s, r, c):
        fcntl.ioctl(s.fd, termios.TIOCSWINSZ, struct.pack("HHHH", r, c, 0, 0))
        s.sc.resize(r, c)
        try: os.kill(s.pid, signal.SIGWINCH)
        except ProcessLookupError: pass

    def pump(s, t=0.4):
        end = time.time() + t
        while time.time() < end:
            if select.select([s.fd], [], [], 0.05)[0]:
                try: d = os.read(s.fd, 65536)
                except OSError: break
                if not d: break
                s.raw += d; s.sc.feed(d)
        return s.sc.text()

    def send(s, data, t=0.4):
        if isinstance(data, str): data = data.encode()
        os.write(s.fd, data); return s.pump(t)

    def click(s, x, y, b=0, t=0.3):  # 1-based
        os.write(s.fd, b"\x1b[<%d;%d;%dM" % (b, x, y)); s.pump(.05)
        return s.send(b"\x1b[<%d;%d;%dm" % (b, x, y), t)

    def wheel(s, x, y, up=False, t=0.3):
        return s.send(b"\x1b[<%d;%d;%dM" % (64 if up else 65, x, y), t)

    def alive(s):
        if getattr(s, "dead", False): return False
        try: p, _ = os.waitpid(s.pid, os.WNOHANG)
        except ChildProcessError: s.dead = True; return False
        if p != 0: s.dead = True
        return p == 0

    def kill(s):
        try: os.kill(s.pid, signal.SIGKILL); os.waitpid(s.pid, 0)
        except Exception: pass


def show(t, title=""):
    print("=" * 10, title, "=" * 10); print(t if isinstance(t, str) else t.sc.text())
