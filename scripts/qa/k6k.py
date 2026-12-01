"""K6 pause / resume / cancel mid attack: payload records must not be lost."""
import sys as _s, os as _o
_a = _s.argv; exec(open(_o.path.join(_o.path.dirname(_o.path.abspath(_a[0])), "k6lib.py")).read()); sys.argv = _a
ID = re.compile(r"[0-9a-v]{20}[0-9a-z]{13}")
def status(s):
    l = scr(s).splitlines(); return l[2][70:] if len(l) > 2 else ""
def oracle_count(s):
    s.send(b"\x1bC", .8); m = re.search(r"Payloads (\d+)", scr(s)); return int(m.group(1)) if m else None
def ids_sent(k): return set(ID.findall(open(k.olog, errors="replace").read()))
def scenario(name, actions):
    k = KK(mod=2, delay=0); s = k.start(40, 140)
    try:
        consent_on(s); to_ritual(k, s, "/slow?q=abc"); one_pos(s); set_type_oracle(s, 40)
        go(s, expect_done=False); s.pump(1.5)
        print(name, "running:", status(s))
        actions(k, s)
        s.pump(3)
        print(name, "end:", status(s).strip())
        sent = ids_sent(k); n = oracle_count(s)
        print(name, "ids seen by origin:", len(sent), "oracle payload list:", n)
        check(name + ": every sent payload is in the Oracle payload list", n is not None and n >= len(sent), (n, len(sent)))
        check(name + ": alive", s.alive())
    finally:
        s.send(b"\x11", .2); s.send(b"\x11", .2); k.close()
def pr(k, s):
    s.send(ALT_P, .8); print("after Alt+P:", status(s).strip()); s.pump(2.5)
    n1 = k.nreq(); s.pump(1.5); print("paused: requests during 1.5s:", k.nreq() - n1)
    s.send(ALT_P, .8); print("resumed:", status(s).strip()); s.pump(1)
    s.send(ALT_K, 1.0); print("cancel:", status(s).strip())
scenario("pause-resume-cancel", pr)
def pc(k, s):
    s.send(ALT_P, .8); s.pump(2.5); s.send(ALT_K, 1.0); print("cancel while paused:", status(s).strip())
scenario("pause-cancel", pc)
def ck(k, s): s.send(ALT_K, 1.0)
scenario("cancel", ck)
def mouse_pc(k, s):
    p = s.scr.find("Pause"); print("pause btn", p); s.send(clk(p[0] + 1, p[1]), .8); s.pump(2.5)
    p = s.scr.find("Resume"); print("resume btn", p)
    if p: s.send(clk(p[0] + 1, p[1]), .8)
    s.pump(.5); p = s.scr.find("Cancel"); print("cancel btn", p)
    if p: s.send(clk(p[0] + 1, p[1]), .8)
scenario("mouse", mouse_pc)
print("FAILS:", [n for n, ok in RES if not ok])
