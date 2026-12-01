"""K6: recovery from unreachable-at-start, and Stopped via mock restart."""
import sys as _s, os as _o
_a = _s.argv; exec(open(_o.path.join(_o.path.dirname(_o.path.abspath(_a[0])), "k6lib.py")).read()); sys.argv = _a
def scen(name, mk, act):
    print("=========", name)
    k = mk(); s = k.start(40, 140)
    try:
        consent_on(s); to_ritual(k, s); base = k.nreq(); one_pos(s); set_type_oracle(s, 4)
        act(k, s)
        show(s, name + " payloads"); 
        go(s, expect_done=False); s.pump(2); show(s, name + " after F4")
        check(name + ": sent count=%d" % (k.nreq() - base), True)
        print("sent:", k.nreq() - base)
        return k, s
    finally:
        pass
def mk_dead():
    k = KK(); k.mp.kill(); time.sleep(.3); return k
k, s = scen("restore-after-down", mk_dead, lambda k, s: None)
# bring mock back on the same port
p = subprocess.Popen([sys.executable, "-I", HERE0 + "/k5_mock.py", str(k.mport)]); k.procs.append(p); time.sleep(8)
show(s, "after mock back")
base = k.nreq(); go(s, expect_done=False); s.pump(3); show(s, "F4 after recovery"); print("sent", k.nreq() - base)
s.send(b"\x11", .2); s.send(b"\x11", .2); k.close()
def restart(k, s): ctl(k.mport, "/_restart", {}); s.pump(8)
k, s = scen("stopped-by-mock-restart", lambda: KK(), restart)
s.send(b"\x11", .2); s.send(b"\x11", .2); k.close()
