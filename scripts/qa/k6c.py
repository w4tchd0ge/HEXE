import sys as _s, os as _o
_a = _s.argv; exec(open(_o.path.join(_o.path.dirname(_o.path.abspath(_a[0])), "k6lib.py")).read()); sys.argv = _a
k = KK(); s = k.start(40, 140)
try:
    print("consent:", consent_on(s))
    to_ritual(k, s); one_pos(s); set_type_oracle(s, 10)
    show(s, "set up")
    go(s); show(s, "results")
    s.pump(3); show(s, "results +3s")
    print("origin reqs:", k.nreq(), k.reqs()[:4], k.stats())
finally:
    s.send(b"\x11", .2); k.close()
