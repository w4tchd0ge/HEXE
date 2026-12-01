#!/usr/bin/env python3
"""V5/V4 QA helpers (builds on v2lib). PATH is stripped so no real nmap/ffuf can run."""
import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v2lib.py")).read())

HOME = QA + "/home"
os.makedirs(QA + "/emptybin", exist_ok=True)
NOTOOLS = {"PATH": QA + "/emptybin"}

def vboot(rows=40, cols=120, nfind=1, keep=False, env=None):
    e = dict(NOTOOLS); e.update(env or {})
    return boot(rows, cols, nfind, env=e, keep=keep)

def pal(s, text, t=.5):
    s.send(b"\x10", .4); s.send(text.encode(), .4); return s.send(b"\r", t)

def lines(s): return s.sc.lines()

def show(s, title="", rows=None): sh(s, title, rows); print("STATUS:", status(s))

def hexe_files(d):
    out = []
    for r, ds, fs in os.walk(d):
        for f in fs: out.append(os.path.join(r, f))
    return sorted(out)

def mode(p): return oct(os.stat(p, follow_symlinks=False).st_mode & 0o7777)

def vboot2(rows=40, cols=120, creates=((0,1),), curls=None, env=None, keep=False, cfg=""):
    """like boot but with custom curl (list of arg-lists) and creates: list of (history_row_y_offset, count)."""
    if not keep: fresh()
    e = dict(NOTOOLS); e.update(env or {})
    op, log = vorigin()
    s = mk(rows, cols, extra_cfg=cfg, env=e); s.op = op; s.log = log
    for a in (curls or [["http://127.0.0.1:%d/p/x?q=0" % op]]):
        curl(s, a[0], *a[1:])
    return s

def export_dialog(s, fmt=None):
    pal(s, "Export findings")

def type_path(s, p):
    # path is prefilled+selected: typing replaces
    s.send(p.encode(), .3)

def row_of(s, pat):
    f = s.find(pat); return f[0] if f else None

DOWN=b"\x1b[B"; UP=b"\x1b[A"; RIGHT=b"\x1b[C"; LEFT=b"\x1b[D"; TAB=b"\t"

def do_export(s, fmt=0, scope=0, status_toggle=(), evidence=True, redact_toggle=False, path=None, enter=True, wait=1.2):
    pal(s, "Export findings")
    s.send(RIGHT * fmt, .2)
    s.send(DOWN, .1); s.send(RIGHT * scope, .2)
    s.send(DOWN, .1)
    cur = 0
    for c in status_toggle:
        s.send(RIGHT * (c - cur), .1); cur = c; s.send(b" ", .1)
    s.send(DOWN, .1)
    if not evidence: s.send(b" ", .1)
    s.send(DOWN, .1)
    if redact_toggle: s.send(b" ", .1)
    s.send(DOWN, .1)
    if path is not None: s.send(path.encode(), .2)
    if enter: s.send(b"\r", wait)
    return s.sc.text()

def do_import(s, path, wait=1.5):
    pal(s, "Import findings")
    s.send(path.encode(), .3)
    return s.send(b"\r", wait)

def dialog_text(s):
    return "\n".join(l for l in s.sc.lines())
