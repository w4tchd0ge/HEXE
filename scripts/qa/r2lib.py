#!/usr/bin/env python3
"""R2 Render QA helpers (builds on e5lib; state under target/qa/b5)."""
import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "e5lib.py")).read())

ALT_R = b"\x1br"
ALT_N = b"\x1bn"


def fresh():
    import shutil
    for d in ("data", "log", "tmp"):
        shutil.rmtree(QA + "/" + d, ignore_errors=True); os.makedirs(QA + "/" + d)


def rorigin():
    port = freeport()
    p = subprocess.Popen([sys.executable, "-I", HERE + "/r2_origin.py", str(port)]); _procs.append(p)
    time.sleep(.6); return port


def curl(s, url, *x, t=20):
    r = subprocess.run(["curl", "-s", "-m", str(t), "-x", "http://127.0.0.1:%d" % s.port, "--output", "/dev/null", *x, url], capture_output=True, text=True)
    s.pump(.4); return r.returncode


def sh(s, title="", rows=None):
    print("=" * 6, title, "=" * 6)
    for i, l in enumerate(s.sc.lines()):
        if rows and not (rows[0] <= i + 1 <= rows[1]): continue
        print("%2d %s" % (i + 1, l))


def boot(rows=40, cols=120, extra_cfg="", env=None, paths=("/json",), keep=False, **k):
    if not keep: fresh()
    op = rorigin()
    s = mk(rows, cols, extra_cfg=extra_cfg, env=env or {}, **k); s.op = op
    for p in paths:
        curl(s, "http://127.0.0.1:%d%s" % (op, p))
    s.send(b"\x1bp", .5)
    return s


def cfgpath(): return QA + "/cfg/config.toml"


def sel(s, i, t=.9):
    s.click(30, 5 + i, t=t)


def resp(s, title="", lo=23, hi=None, x0=60):
    print("-" * 4, title)
    hi = hi or s.sc.rows
    for i, l in enumerate(s.sc.lines()):
        if lo <= i + 1 <= hi: print("%2d %s" % (i + 1, l[x0:]))
