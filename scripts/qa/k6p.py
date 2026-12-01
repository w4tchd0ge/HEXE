"""K6: settings/server changes while an attack runs."""
import sys as _s, os as _o
_a = _s.argv; exec(open(_o.path.join(_o.path.dirname(_o.path.abspath(_a[0])), "k6lib.py")).read()); sys.argv = _a
def status(s):
    l = scr(s).splitlines(); return l[2][60:].strip() if len(l) > 2 else ""
def scen(name, act, mod=1):
    print("=====", name)
    k = KK(mod=mod, delay=0); s = k.start(40, 140)
    try:
        consent_on(s); to_ritual(k, s, "/slow?q=abc"); one_pos(s); set_type_oracle(s, 40)
        go(s, expect_done=False); s.pump(1.5); print("running:", status(s))
        act(k, s); s.pump(1)
        print("after act:", status(s), "| bar:", scr(s).splitlines()[-1][:130].strip())
        end = time.time() + 30
        while time.time() < end and not re.search(r"finished|cancelled|failed", status(s)): s.pump(.5)
        print("end:", status(s), "sent", k.nreq())
        L = scr(s).splitlines(); print("\n".join(l[:150] for l in L[3:9]))
        print("hit rows:", len([l for l in L if re.search(r"(DNS|HTTP)\s+\d+ms|(DNS|HTTP)\s+[\d.]+ ?m?s", l)]))
        check(name + ": alive", s.alive()); show(s, name + " end") if os.environ.get("V") else None
    finally:
        s.send(b"\x11", .2); s.send(b"\x11", .2); k.close()
def off(k, s):
    open(k.d + "/cfg/config.toml", "w").write('[proxy]\nlisten = "127.0.0.1:%d"\n' % k.pport); s.pump(3)
scen("config-off-hotreload", off)
def other(k, s):
    open(k.d + "/cfg/config.toml", "w").write(k.cfg.replace("localhost:%d" % k.mport, "localhost:1")); s.pump(3)
scen("config-server-changed", other)
def killm(k, s): k.mp.kill(); s.pump(3)
scen("server-killed", killm)
def ctl_down(k, s): ctl(k.mport, "/_down?on=1", {}); s.pump(4); ctl(k.mport, "/_down?on=0", {}); s.pump(3)
scen("server-503-flap", ctl_down)
print("FAILS:", [n for n, ok in RES if not ok])
