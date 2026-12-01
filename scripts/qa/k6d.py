"""K6 disabled states: off / no consent / stopped / unreachable. Start must refuse, nothing sent."""
import sys as _s, os as _o
_a = _s.argv; exec(open(_o.path.join(_o.path.dirname(_o.path.abspath(_a[0])), "k6lib.py")).read()); sys.argv = _a
def case(name, mk, consent, pre=None, want=None):
    print("=========", name)
    k = mk(); s = k.start(40, 140)
    try:
        if consent == "yes": consent_on(s)
        elif consent == "wait": waitfor(s, "Turn on Oracle", 5); s.pump(1.3)
        elif consent == "esc": waitfor(s, "Turn on Oracle", 5); s.pump(1.3); s.send(b"\x1b", .6)
        if pre: pre(k, s)
        to_ritual(k, s); base = k.nreq(); one_pos(s); set_type_oracle(s, 5)
        show(s, name + " payloads")
        t = scr(s)
        go(s, expect_done=False); s.pump(1.5)
        show(s, name + " after F4")
        check(name + ": nothing sent", k.nreq() == base, k.reqs())
        check(name + ": no out-of-scope dialog", "out of scope" not in scr(s))
        if want: check(name + ": reason shown " + want, want in t, "")
        # also mouse Start button
        p = s.scr.find("▶ Start")
        if p: s.send(clk(p[0] + 2, p[1]), 1.5)
        s.pump(1.5); check(name + ": mouse Start sends nothing", k.nreq() == base and "out of scope" not in scr(s))
        # palette start / F4 from other views
        results_view(s); show(s, name + " results view")
        check(name + " alive", s.alive())
    finally:
        try: s.send(b"\x11", .2); s.send(b"\x11", .2)
        except Exception: pass
        k.close()
# off: backend none
def mk_off():
    k = KK(); open(k.d + "/cfg/config.toml", "w").write('[proxy]\nlisten = "127.0.0.1:%d"\n' % k.pport); return k
case("off", mk_off, None, want="Oracle is off")
case("noconsent-esc", lambda: KK(), "esc")
def kill_mock(k, s): k.mp.kill(); s.pump(3)
case("unreachable-after-on", lambda: KK(), "yes", pre=kill_mock)
def mk_dead():
    k = KK(); k.mp.kill(); time.sleep(.3); return k
case("unreachable-from-start", mk_dead, "yes")
def mk_tok():
    k = KK(); k.mp.kill(); time.sleep(.3)
    k.mock("secret"); time.sleep(.5); return k
case("stopped-bad-token", mk_tok, "yes")
print("FAILS:", [n for n, ok in RES if not ok])
