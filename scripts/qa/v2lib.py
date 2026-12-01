#!/usr/bin/env python3
"""V2/V3 Findings QA helpers (builds on e5lib; state under target/qa/b5)."""
import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "e5lib.py")).read())

def vorigin():
    port = freeport(); log = QA + "/origin.log"; open(log, "w").close()
    p = subprocess.Popen([sys.executable, HERE + "/v2_origin.py", str(port), log]); _procs.append(p)
    time.sleep(.5); return port, log

def curl(s, url, *x, t=10):
    r = subprocess.run(["curl", "-s", "-m", str(t), "-x", "http://127.0.0.1:%d" % s.port, *x, url], capture_output=True, text=True)
    s.pump(.5); return r.stdout

def fresh():
    """wipe project data so each run starts clean"""
    import shutil
    for d in ("data", "log", "tmp"):
        shutil.rmtree(QA + "/" + d, ignore_errors=True); os.makedirs(QA + "/" + d)

CS_F = b"\x1b[102;6u"   # kitty ctrl+shift+f
ALT_SF = b"\x1bF"       # alt+shift+f legacy
ALT_F = b"\x1bf"
ESC = b"\x1b"

def sh(s, title="", rows=None):
    print("=" * 6, title, "=" * 6)
    for i, l in enumerate(s.sc.lines()):
        if re.fullmatch(r"[┃│ ]*", l) or re.fullmatch(r"[┃│]\s*[┃│]?[┃│]?\s*[┃│]?", l): continue
        if rows and not (rows[0] <= i + 1 <= rows[1]): continue
        print("%2d %s" % (i + 1, l))

def status(s): return s.sc.lines()[s.sc.rows - 1]

def rclick(s, x, y, t=.4): return s.click(x, y, b=2, t=t)

def go_findings(s): return s.send(b"\x1bF", .5)

def menu_click(s, label, off=3):
    p = s.find(label)
    if not p: return False
    s.click(p[-1][0] + off, p[-1][1]); return True

def tool_of(s):
    st = status(s); return st.strip().split("│")[0].strip()

def drag(s, x1, y1, x2, y2):
    os.write(s.fd, b"\x1b[<0;%d;%dM" % (x1, y1)); s.pump(.05)
    os.write(s.fd, b"\x1b[<32;%d;%dM" % (x2, y2)); s.pump(.05)
    s.send(b"\x1b[<0;%d;%dm" % (x2, y2), .3)

KITTY = bool(os.environ.get("KITTY"))
def _kbd(s):
    if b"\x1b[?u" in s.raw: os.write(s.fd, (b"\x1b[?1u" if KITTY else b"\x1b[?0u") + b"\x1b[?62c")
S.kbd = _kbd
def olog(log): return open(log).read()

def boot(rows=40, cols=120, nfind=1, extra_cfg="", env=None, keep=False):
    """fresh app with nfind findings created from one history row; ends in the Findings tab (list focus)."""
    if not keep: fresh()
    op, log = vorigin()
    s = mk(rows, cols, extra_cfg=extra_cfg, env=env or {}); s.op = op; s.log = log
    curl(s, "http://127.0.0.1:%d/p/x?q=0" % op)
    s.send(b"\x1bp"); s.click(30, 6 if rows >= 30 else 6)
    for i in range(nfind):
        os.write(s.fd, ALT_F); s.pump(.1)
    s.pump(.8); go_findings(s)
    return s

def st(s, title, rows=None, keys=None, t=.4):
    if keys is not None: s.send(keys, t)
    sh(s, title, rows); print("STATUS:", status(s))
