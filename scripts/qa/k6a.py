import sys as _s, os as _o
_a = _s.argv; exec(open(_o.path.join(_o.path.dirname(_o.path.abspath(_a[0])), "k6lib.py")).read()); sys.argv = _a
k = KK(); s = k.start(40, 140)
try:
    print("consent:", consent_on(s))
    to_ritual(k, s); show(s, "ritual positions")
    s.send(b"\x1b[1;3C", .6); show(s, "payloads")
finally:
    s.send(b"\x11", .2); k.close()
