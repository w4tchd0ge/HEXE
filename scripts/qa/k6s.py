"""K6 rapid jumps: i / Alt+4 / j / k / x / chips, hammered."""
import sys as _s, os as _o, random
_a = _s.argv; exec(open(_o.path.join(_o.path.dirname(_o.path.abspath(_a[0])), "k6lib.py")).read()); sys.argv = _a
k = KK(mod=2, delay=0); s = k.start(40, 140)
try:
    consent_on(s); to_ritual(k, s); one_pos(s); set_type_oracle(s, 60)
    go(s); s.pump(3)
    random.seed(1)
    chips = s.scr.find("hits")
    seq = [b"i", b"\x1b4", b"j", b"k", b"i", b"\x1bC", b"\x1b4", b"s", b"S", b"x", b"g", b"G", b"i\x1b4i\x1b4i\x1b4", b"\x1b[6~", b"\x1b[5~"]
    t0 = time.time()
    for n in range(400):
        s.send(random.choice(seq), .01)
        if n % 50 == 0 and chips: s.send(clk(chips[0] + 1, chips[1]), .01)
    s.pump(2); print("alive", s.alive(), "%.1fs" % (time.time() - t0))
    show(s, "end")
    s.send(b"\x1b4", .5); show(s, "back")
    check("alive after rapid jumps", s.alive())
finally:
    s.send(b"\x11", .2); s.send(b"\x11", .2); k.close()
