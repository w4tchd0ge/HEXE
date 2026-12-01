"""K6: >500 payloads; hit for an early payload (request 2) must still be attributed."""
import sys as _s, os as _o
_a = _s.argv; exec(open(_o.path.join(_o.path.dirname(_o.path.abspath(_a[0])), "k6lib.py")).read()); sys.argv = _a
def status(s):
    l = scr(s).splitlines(); return l[2][60:].strip() if len(l) > 2 else ""
k = KK(only="3,4", delay=2); s = k.start(40, 140)
try:
    consent_on(s); to_ritual(k, s); one_pos(s); set_type_oracle(s, 0)
    for _ in range(10): s.send(UP, .03)
    s.send(DOWN, .1); s.send(DOWN, .2); s.send(b"\r", .2); s.send(b"\x01", .1); s.send(b"1200", .1); s.send(b"\r", .5)
    go(s); s.pump(5)
    L = scr(s).splitlines(); print("\n".join(l[:160] for l in L[3:10]))
    s.send(b"g", .3); s.send(DOWN, .3); s.send(b"i", 1.2)
    s.send(b"\x1bC", 1.0); show(s, "jump from old row 2")
finally:
    s.send(b"\x11", .2); s.send(b"\x11", .2); k.close()
