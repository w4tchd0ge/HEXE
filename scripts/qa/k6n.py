"""K6 huge attack vs a closed port (fast errors): row cap, memory, responsiveness, cancel, payload list."""
import sys as _s, os as _o
_a = _s.argv; exec(open(_o.path.join(_o.path.dirname(_o.path.abspath(_a[0])), "k6lib.py")).read()); sys.argv = _a
def status(s):
    l = scr(s).splitlines(); return l[2][60:].strip() if len(l) > 2 else ""
def rss(pid):
    try: return int([l for l in open("/proc/%d/status" % pid) if l.startswith("VmRSS")][0].split()[1]) // 1024
    except Exception: return -1
N = sys.argv[1] if len(sys.argv) > 1 else "260000"
k = KK(mod=1000000, delay=0); s = k.start(40, 140)
try:
    consent_on(s); to_ritual(k, s); one_pos(s); set_type_oracle(s, 0)
    # set count
    for _ in range(10): s.send(UP, .03)
    s.send(DOWN, .1); s.send(DOWN, .2); s.send(b"\r", .2); s.send(b"\x01", .1); s.send(N.encode(), .1); s.send(b"\r", .5)
    s.send(b"\x1b[1;3C", .5)
    for _ in range(10): s.send(UP, .03)
    s.send(b"\r", .2); s.send(b"\x01", .1); s.send(b"256", .1); s.send(b"\r", .4)
    for _ in range(3): s.send(DOWN, .1)
    s.send(b"\r", .2); s.send(b"\x01", .1); s.send(b"0", .1); s.send(b"\r", .4)
    print([l[2:60] for l in scr(s).splitlines() if "Concurrency" in l or "Retries" in l])
    k.procs[-1].kill(); time.sleep(.3)   # origin gone -> connection refused
    base_rss = rss(s.pid); t0 = time.time()
    go(s, expect_done=False)
    for i in range(12):
        s.pump(5); print("t=%3ds" % (time.time() - t0), status(s), "rss=%dMB" % rss(s.pid), flush=True)
        if re.search(r"finished|cancelled|failed", status(s)): break
    t1 = time.time(); s.send(b"j", .2); s.pump(.3); print("key latency probe ok", time.time() - t1)
    s.send(ALT_K, 3); print("after cancel:", status(s), "rss=%dMB" % rss(s.pid))
    show(s, "results") if os.environ.get("V") else None
    L = scr(s).splitlines(); print([l.strip("┃ ")[:120] for l in L if "not kept" in l or "Results" in l][:3]); print("toasts:", L[-1][60:].strip())
    s.send(b"\x1bC", 1.5); s.send(b"\x1b[B",.1); show(s, "oracle"); m = re.search(r"Payloads ([\d,]+)", scr(s)); print("oracle payload list:", m and m.group(1), "rss=%dMB" % rss(s.pid))
    check("alive", s.alive())
finally:
    s.send(b"\x11", .2); s.send(b"\x11", .2); k.close()
