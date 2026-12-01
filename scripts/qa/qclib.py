#!/usr/bin/env python3
"""Quick Cast QA helpers (builds on b5lib). exec() it. State under target/qa/b5."""
import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "b5lib.py")).read())
OLOG = QA + "/origin.log"


def origin(port=None):
    port = port or freeport(); open(OLOG, "w").close()
    p = subprocess.Popen([sys.executable, "-I", HERE + "/qc_origin.py", str(port), OLOG]); time.sleep(.5); p.port = port; return p


def olog(): return open(OLOG, "rb").read().decode("latin1").splitlines()


def clk(x, y, b=0): return b"\x1b[<%d;%d;%dM\x1b[<%d;%d;%dm" % (b, x, y, b, x, y)


def drag(s, x1, y1, x2, y2):
    s.send(b"\x1b[<0;%d;%dM" % (x1, y1), .1)
    for i in range(1, 6): s.send(b"\x1b[<32;%d;%dM" % (x1 + (x2 - x1) * i // 5, y1 + (y2 - y1) * i // 5), .05)
    s.send(b"\x1b[<0;%d;%dm" % (x2, y2), .2)


def mk(rows=40, cols=120, extra_cfg="", env=None, **k):
    p = freeport(); e = {"HEXE_KEYCHAIN": "memory"}; e.update(env or {})
    s = S(rows, cols, cfg='[proxy]\nlisten = "127.0.0.1:%d"\nupstream_tls_verify = false\n%s' % (p, extra_cfg), env=e, **k); s.port = p; return s


def show(s, t=""):
    print("=" * 8, t, "=" * 8)
    for i, l in enumerate(s.sc.lines()): print("%2d|%s" % (i + 1, l))
