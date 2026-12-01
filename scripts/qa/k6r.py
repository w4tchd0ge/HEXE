"""K6: sizes (60x16, 80x24, 120x40, 20x8, 300x80) for Payloads form + Results with Interactions; resize during attack."""
import sys as _s, os as _o
_a = _s.argv; exec(open(_o.path.join(_o.path.dirname(_o.path.abspath(_a[0])), "k6lib.py")).read()); sys.argv = _a
k = KK(mod=2, delay=0); s = k.start(40, 140)
try:
    consent_on(s); to_ritual(k, s, "/slow?q=abc"); one_pos(s); set_type_oracle(s, 30)
    for (r, c) in [(24, 80), (16, 60), (40, 120)]:
        s.resize(r, c); s.pump(.5); show(s, "payloads %dx%d" % (r, c))
    go(s, expect_done=False); s.pump(1)
    for (r, c) in [(16, 60), (24, 80), (8, 20), (80, 300), (24, 80)]:
        s.resize(r, c); s.pump(.6); print("alive", s.alive(), r, c)
        if (r, c) in [(16, 60), (24, 80)]: show(s, "results running %dx%d" % (r, c))
    end = time.time() + 40
    while time.time() < end and not re.search(r"finished", scr(s)): s.pump(.5)
    s.pump(2); s.resize(24, 80); s.pump(.5); s.send(b"g", .3); show(s, "results done 80x24")
    s.resize(16, 60); s.pump(.5); show(s, "results done 60x16")
    s.send(b"i", .8); show(s, "i at 60x16")
    s.resize(40, 120); s.pump(.5); show(s, "oracle 120x40")
    check("alive", s.alive())
finally:
    s.send(b"\x11", .2); s.send(b"\x11", .2); k.close()
