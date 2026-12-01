#!/usr/bin/env python3
"""Smash harness: A6_lib pty driver + a minimal screen emulator (no pyte)."""
import os, re, sys, time, unicodedata, fcntl, termios, struct, signal
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from A6_lib import T, answer

CSI = re.compile(r"\x1b\[([0-9;?<>=:]*)([ -/]*)([@-~])")
OSC = re.compile(r"\x1b[\]P_^][^\x07\x1b]*(\x07|\x1b\\)")


class Screen:
    def __init__(s, rows, cols):
        s.resize(rows, cols)
        s.buf = b""

    def resize(s, rows, cols):
        rows, cols = max(1, rows), max(1, cols)
        s.rows, s.cols = rows, cols
        s.g = [[" "] * cols for _ in range(rows)]
        s.r = s.c = 0

    def feed(s, data):
        data = s.buf + data
        s.buf = b""
        t = data.decode("utf8", "replace")
        i = 0
        n = len(t)
        while i < n:
            ch = t[i]
            if ch == "\x1b":
                m = CSI.match(t, i)
                if m:
                    s.csi(m.group(1), m.group(3))
                    i = m.end()
                    continue
                m = OSC.match(t, i)
                if m:
                    i = m.end()
                    continue
                if i + 1 >= n or t[i + 1] in "[]P_^":
                    s.buf = t[i:].encode()
                    return
                i += 2
                continue
            if ch == "\r":
                s.c = 0
            elif ch == "\n":
                s.r = min(s.r + 1, s.rows - 1)
            elif ch == "\b":
                s.c = max(0, s.c - 1)
            elif ch >= " ":
                w = 2 if unicodedata.east_asian_width(ch) in "WF" else (0 if unicodedata.combining(ch) else 1)
                if w and 0 <= s.c < s.cols and 0 <= s.r < s.rows:
                    s.g[s.r][s.c] = ch
                    if w == 2 and s.c + 1 < s.cols:
                        s.g[s.r][s.c + 1] = ""
                s.c += w
            i += 1

    def csi(s, p, f):
        a = [int(x) if x.isdigit() else 0 for x in re.split("[;:]", p.lstrip("?<>=="))] if p else []
        g = lambda k, d=1: (a[k] if len(a) > k and a[k] else d)
        if f in "Hf":
            s.r = min(g(0) - 1, s.rows - 1)
            s.c = min(g(1) - 1, s.cols - 1)
        elif f == "A":
            s.r = max(0, s.r - g(0))
        elif f == "B":
            s.r = min(s.rows - 1, s.r + g(0))
        elif f == "C":
            s.c = min(s.cols - 1, s.c + g(0))
        elif f == "D":
            s.c = max(0, s.c - g(0))
        elif f == "G":
            s.c = min(g(0) - 1, s.cols - 1)
        elif f == "d":
            s.r = min(g(0) - 1, s.rows - 1)
        elif f == "J":
            m = a[0] if a else 0
            if m in (2, 3):
                s.g = [[" "] * s.cols for _ in range(s.rows)]
            elif m == 0:
                for c in range(s.c, s.cols):
                    s.g[s.r][c] = " "
                for r in range(s.r + 1, s.rows):
                    s.g[r] = [" "] * s.cols
        elif f == "K":
            m = a[0] if a else 0
            rng = range(s.c, s.cols) if m == 0 else range(0, s.c + 1) if m == 1 else range(s.cols)
            for c in rng:
                s.g[s.r][c] = " "
        elif f == "X":
            for c in range(s.c, min(s.cols, s.c + g(0))):
                s.g[s.r][c] = " "

    def text(s):
        return "\n".join("".join(x for x in row).rstrip() for row in s.g)


class H:
    """Drive hexe; track DEC private modes from the output stream."""

    def __init__(s, rows=40, cols=120, env=None, kbd=True, extra_cfg=""):
        s.rows, s.cols = rows, cols
        s.t = T(env=env, rows=rows, cols=cols, extra_cfg=extra_cfg)
        s.scr = Screen(rows, cols)
        s.ans = answer(kbd=kbd)
        s.mon = b""
        s.pump(1.5)

    def _on(s, t, o):
        s.ans(t, o)
        s.scr.feed(o)
        s.mon += o

    def pump(s, t=0.3):
        s.t.pump(t, s._on)

    def send(s, b, t=0.15):
        s.t.send(b, t, s._on)

    def blast(s, data, chunk=65536, deadline=120):
        """Write `data` as fast as the pty takes it while draining output (no harness deadlock)."""
        import select
        end = time.time() + deadline
        i = 0
        fcntl.fcntl(s.t.fd, fcntl.F_SETFL, fcntl.fcntl(s.t.fd, fcntl.F_GETFL) | os.O_NONBLOCK)
        while i < len(data) and time.time() < end:
            r, w, _ = select.select([s.t.fd], [s.t.fd], [], 0.05)
            if r:
                try:
                    o = os.read(s.t.fd, 65536)
                except OSError:
                    s.t.alive = False
                    return False
                s._on(s.t, o)
            if w:
                try:
                    i += os.write(s.t.fd, data[i:i + chunk])
                except (BlockingIOError, OSError):
                    pass
        return i >= len(data)

    def resize(s, rows, cols):
        fcntl.ioctl(s.t.fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))
        os.kill(s.t.pid, signal.SIGWINCH)
        s.scr.resize(rows, cols)
        s.rows, s.cols = rows, cols

    def screen(s):
        return s.scr.text()

    def alive(s):
        try:
            r, _ = os.waitpid(s.t.pid, os.WNOHANG)
            return r == 0
        except ChildProcessError:
            return False

    def modes(s):
        st = {}
        for m in re.finditer(rb"\x1b\[\?([0-9;]+)([hl])", s.mon):
            for code in m.group(1).split(b";"):
                st[int(code)] = m.group(2) == b"h"
        kb = re.findall(rb"\x1b\[([<>=])(\d*)u", s.mon)
        return st, kb

    def close(s):
        s.t.kill()
