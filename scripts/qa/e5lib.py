#!/usr/bin/env python3
"""E5 hover QA helpers (builds on b5lib: state under target/qa/b5)."""
import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "b5lib.py")).read())

def cfgfor(s_port, extra=""):
    return '[proxy]\nlisten = "127.0.0.1:%d"\nupstream_tls_verify = false\n%s' % (s_port, extra)

def mk(rows=40, cols=120, extra_cfg="", **k):
    p = freeport()
    s = S(rows, cols, cfg=cfgfor(p, extra_cfg), **k); s.port = p; return s

def move(s, x, y, t=.25):
    return s.send(b"\x1b[<35;%d;%dM" % (x, y), t)

def style(s, x, y):
    c = s.cellat(x, y); return (c.ch, c.fg, c.bg, tuple(sorted(c.at)))

def rowstyles(s, y):
    """Distinct (bg,at) along a row -> list of (x, bg, at)."""
    out = []; prev = None
    for x in range(1, s.sc.cols + 1):
        c = s.cellat(x, y); k = (c.bg, tuple(sorted(c.at)))
        if k != prev: out.append((x, c.bg, tuple(sorted(c.at)))); prev = k
    return out

def cpu(pid, secs=2.0):
    def t():
        f = open("/proc/%d/stat" % pid).read().rsplit(")", 1)[1].split()
        return int(f[11]) + int(f[12])
    a = t(); time.sleep(secs); b = t()
    return (b - a) / os.sysconf("SC_CLK_TCK") / secs * 100
