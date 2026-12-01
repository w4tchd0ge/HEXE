import sys as _s, os as _o
_a = _s.argv; exec(open(_o.path.join(_o.path.dirname(_o.path.abspath(_a[0])), "k6lib.py")).read()); sys.argv = _a
k = KK(mod=1); s = k.start(40, 140)
try:
    consent_on(s); to_ritual(k, s); two_pos(s)
    print("\n".join(l[:165] for l in scr(s).splitlines()[3:16]))
    x, y = s.scr.find("Attack ‹"); print("attack at", x, y)
    s.send(clk(x + 9, y), .5); print("\n".join(l[82:165] for l in scr(s).splitlines()[3:10]))
    s.send(RIGHT, .3); print("\n".join(l[82:165] for l in scr(s).splitlines()[3:10]))
finally:
    s.send(b"\x11", .2); s.send(b"\x11", .2); k.close()
