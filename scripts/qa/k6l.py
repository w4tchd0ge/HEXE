"""K6 huge count; cancel early; minted vs sent."""
import sys as _s, os as _o
_a = _s.argv; exec(open(_o.path.join(_o.path.dirname(_o.path.abspath(_a[0])), "k6lib.py")).read()); sys.argv = _a
def status(s):
    l = scr(s).splitlines(); return l[2][60:] if len(l) > 2 else ""
N = int(sys.argv[1]) if len(sys.argv) > 1 else 100000
k = KK(mod=50, delay=0); s = k.start(40, 140)
try:
    consent_on(s); to_ritual(k, s, "/slow?q=abc"); one_pos(s); set_type_oracle(s, N)
    t0 = time.time(); go(s, expect_done=False); s.pump(3)
    print("running:", status(s).strip(), "origin reqs", k.nreq())
    s.send(ALT_K, 1.5); print("after cancel:", status(s).strip(), "origin", k.nreq(), "alive", s.alive())
    s.pump(2)
    s.send(b"\x1bC", 1.0); m = re.search(r"Payloads (\d+)", scr(s)); print("oracle payload list:", m and m.group(1))
    show(s, "oracle")
finally:
    s.send(b"\x11", .2); s.send(b"\x11", .2); k.close()
