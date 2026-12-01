"""K6 count edge cases."""
import sys as _s, os as _o
_a = _s.argv; exec(open(_o.path.join(_o.path.dirname(_o.path.abspath(_a[0])), "k6lib.py")).read()); sys.argv = _a
def form(s): return [l[1:140].strip("┃ ").rstrip() for l in scr(s).splitlines() if re.search(r"Count|requests|Problem|Set 1|toast|!|✗", l)]
k = KK(mod=2); s = k.start(40, 140)
try:
    consent_on(s); to_ritual(k, s); one_pos(s); set_type_oracle(s)
    base = k.nreq()
    def setc(v):
        s.send(b"\x1b", .2)
        for _ in range(10): s.send(UP, .03)
        s.send(DOWN, .1); s.send(DOWN, .2); s.send(b"\r", .2); s.send(b"\x01", .1); s.send(v.encode(), .1); s.send(b"\r", .5)
    for v in ["0", "abc", "-5", "99999999999999999999", "18446744073709551616", "4294967296", "1000000", "5", ""]:
        setc(v)
        L = scr(s).splitlines()
        print("count=%-24r type: %-34s count row: %-22s hdr: %-18s status: %s" % (v, [l[2:48].strip("┃ ") for l in L if "Type" in l], [l[2:40].strip("┃ ") for l in L if "Count" in l], L[2][100:].strip(), L[-1][80:].strip()))
        print("      problems:", [l[2:100].strip("┃ ") for l in L if re.search(r"Set 1:", l)])
    # Count 0 start
    setc("0")
    go(s, expect_done=False); s.pump(1.5); print("count 0 start ->", scr(s).splitlines()[2][60:].strip(), "|", scr(s).splitlines()[-1][80:].strip(), "origin", k.nreq() - base)
    check("count 0 sends nothing", k.nreq() == base)
    check("alive", s.alive())
    # empty count
    s.send(DOWN, .2) if False else None
finally:
    s.send(b"\x11", .2); s.send(b"\x11", .2); k.close()
