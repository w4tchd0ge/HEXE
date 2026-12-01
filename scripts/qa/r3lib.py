#!/usr/bin/env python3
"""R3/E6 QA helpers (builds on r2lib). Fixtures: target/qa/r3fx (scripts/qa/r3_fixtures.py)."""
import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r2lib.py")).read())
FX = ROOT + "/target/qa/r3fx"
EXTLOG = QA + "/extlog.txt"


def rorigin():
    port = freeport()
    try: os.remove(EXTLOG)
    except OSError: pass
    p = subprocess.Popen([sys.executable, "-I", HERE + "/r3_origin.py", str(port), FX, EXTLOG]); _procs.append(p)
    time.sleep(.6); return port


def osc52(raw):
    """Decoded OSC 52 payloads in the raw pty output."""
    import base64
    out = []
    for m in re.finditer(rb"\x1b\]52;[a-z]*;([A-Za-z0-9+/=]*)(?:\x07|\x1b\\)", raw):
        try: out.append(base64.b64decode(m.group(1)))
        except Exception: out.append(b"<bad>")
    return out


def drag(s, x0, y0, x1, y1, steps=4, t=.4):
    os.write(s.fd, b"\x1b[<0;%d;%dM" % (x0, y0)); s.pump(.08)
    for i in range(1, steps + 1):
        x = x0 + (x1 - x0) * i // steps; y = y0 + (y1 - y0) * i // steps
        os.write(s.fd, b"\x1b[<32;%d;%dM" % (x, y)); s.pump(.05)
    os.write(s.fd, b"\x1b[<0;%d;%dm" % (x1, y1)); return s.pump(t)


CTRL_C = b"\x03"; CTRL_A = b"\x01"


def sel(s, i, t=.9):
    s.click(30, 6 + i, t=t)


def pane(s, lo=23, hi=None, x0=0):
    hi = hi or s.sc.rows
    return "\n".join("%2d %s" % (i + 1, l[x0:]) for i, l in enumerate(s.sc.lines()) if lo <= i + 1 <= hi)


def show_row(s, i, t=1.5, title=""):
    sel(s, i); s.send(ALT_R, t); print("-" * 5, title or i); print(pane(s, 23))


def screen_text(s, x0, y0, x1, y1, incl_end=False):
    """Text on screen from cell (x0,y0) to (x1,y1) (1-based), lines joined by \\n; end exclusive unless incl_end."""
    out = []
    for y in range(y0, y1 + 1):
        row = s.sc.lines()[y - 1]
        a = x0 - 1 if y == y0 else 0
        b = (x1 - 1 + (1 if incl_end else 0)) if y == y1 else len(row)
        out.append(row[a:b])
    return out


def do_copy(s, x0, y0, x1, y1, key=CTRL_C, steps=4):
    """Drag, then key; returns (before-lines from screen, clipboard payloads, status-bar)."""
    before = screen_text(s, x0, y0, x1, y1)
    n = len(s.raw)
    drag(s, x0, y0, x1, y1, steps=steps)
    s.send(key, .5)
    return before, osc52(s.raw[n:]), s.sc.lines()[-1].strip()


def expect_text(s, x0, y0, x1, y1, left, right):
    """Expected clipboard for a drag press (x0,y0) -> release (x1,y1), end cell exclusive (caret model), inside pane inner cols [left,right]."""
    rows = s.sc.lines(); out = []
    for y in range(y0, y1 + 1):
        r = rows[y - 1]
        a = (x0 if y == y0 else left) - 1
        b = ((x1 - 1) if y == y1 else right)
        seg = r[a:b]
        out.append(seg.rstrip() if y != y1 else seg)
    return "\n".join(out)


def e6(s, name, x0, y0, x1, y1, left, right, key=CTRL_C):
    exp = expect_text(s, x0, y0, x1, y1, left, right)
    n = len(s.raw); drag(s, x0, y0, x1, y1); s.send(key, .5)
    c = osc52(s.raw[n:])
    got = c[-1].decode("utf8", "replace") if c else None
    ok = got is not None and got.replace("\r", "").rstrip() == exp.replace("\r", "").rstrip()
    print(("PASS " if ok else "FAIL ") + "E6 " + name, "" if ok else "\n   exp=%r\n   got=%r\n   status=%r" % (exp, got, s.sc.lines()[-1].strip()[:90]))
    return ok


def find_marker(s, marker, nth=0, xmin=0):
    """(col, row) 1-based of the nth occurrence of marker on screen."""
    hits = []
    for y, l in enumerate(s.sc.lines()):
        i = l.find(marker, xmin)
        if i >= 0: hits.append((i + 1, y + 1))
    return hits[nth] if len(hits) > nth else None


def e6_at(s, name, marker, right, nth=0, xmin=0, dx0=5, dx1=18, dy=2, key=CTRL_C):
    """Drag in the pane that shows `marker` (e.g. 'line01'): from marker col+dx0 on its row to marker col+dx1, dy rows lower."""
    m = find_marker(s, marker, nth, xmin)
    if not m: print("SKIP E6 " + name + ": marker %r not on screen" % marker); return None
    x, y = m
    return e6(s, name, x + dx0, y, x + dx1, y + dy, x, right, key)
