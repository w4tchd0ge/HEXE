"""K6: compare Count 0 for Null payloads vs Oracle payloads."""
import sys as _s, os as _o
_a = _s.argv; exec(open(_o.path.join(_o.path.dirname(_o.path.abspath(_a[0])), "k6lib.py")).read()); sys.argv = _a
k = KK(); s = k.start(40, 140)
try:
    consent_on(s); to_ritual(k, s); one_pos(s); payloads_view(s); s.send(DOWN, .2)
    for _ in range(5): s.send(RIGHT, .2)
    print([l[2:60] for l in scr(s).splitlines() if "Type" in l or "Count" in l or "Requests" in l or "requests" in l or "Set 1" in l])
    s.send(DOWN, .2); s.send(b"\r", .2); s.send(b"\x01", .1); s.send(b"0", .1); s.send(b"\r", .4)
    print([l[2:70] for l in scr(s).splitlines() if "Type" in l or "Count" in l or "equests" in l or "Set 1" in l])
    go(s, expect_done=False); s.pump(1.5); print(scr(s).splitlines()[2][60:], "|", scr(s).splitlines()[-1][60:])
finally:
    s.send(b"\x11", .2); s.send(b"\x11", .2); k.close()
