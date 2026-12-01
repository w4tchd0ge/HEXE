#!/usr/bin/env python3
"""R2: Oracle Raw|Render chips (offline k5 mock). usage: HEXE_BIN=... python3 -I scripts/qa/r2o.py"""
import sys as _s, os as _o
_R = _o.path.abspath(_o.path.join(_o.path.dirname(_o.path.abspath(_s.argv[0])), "..", "..", "target", "qa", "k"))
for _d in ("home", "tmp"): _o.makedirs(_R + "/" + _d, exist_ok=True)
_o.environ.update(HOME=_R + "/home", TMPDIR=_R + "/tmp"); import tempfile; tempfile.tempdir = _R + "/tmp"
_a = _s.argv; exec(open(_o.path.join(_o.path.dirname(_o.path.abspath(_a[0])), "k5.py")).read().split("if \"consent\" in want:")[0]); sys.argv = _a; want = set()
k, s = ready(); s.send(ALT_C, .6); pid, full = pid_of(s) if tab(s) is None else (None, None)
tab(s); pid, full = pid_of(s); print("pid", pid)
hit(k, pid, "http", resp="HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 40\r\n\r\n<html><title>Oracle</title>x\x1b]0;PWN\x07</html>")
s.pump(3)
s.send(b"j", .5)
print("\n".join(l[:140] for l in lines(s)[12:]))
ARIGHT = b"\x1b[1;3C"
s.send(ARIGHT, .5)
print("---- response shown"); print("\n".join(l[:140] for l in lines(s)[12:]))
s.send(b"\x1br", .8)
print("---- alt+r"); print("\n".join(l[:140] for l in lines(s)[12:]))
p = s.scr.find("Raw")
print("raw chip at", p)
s.send(b"\x1br", .8)
print("---- alt+r again"); print("\n".join(l[:140] for l in lines(s)[12:]))
k.close()
