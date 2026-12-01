import sys as _s, os as _o
_a = _s.argv; exec(open(_o.path.join(_o.path.dirname(_o.path.abspath(_a[0])), "k6lib.py")).read()); sys.argv = _a
k = KK(); s = k.start(40, 140)
try:
    print("consent:", consent_on(s))
    to_ritual(k, s); one_pos(s); payloads_view(s)
    show(s, "payloads")
    s.send(DOWN, .3); 
    for i in range(6): s.send(RIGHT, .3)
    show(s, "after 6 rights on Type?")
    s.send(DOWN, .3); show(s, "down")
finally:
    s.send(b"\x11", .2); k.close()
