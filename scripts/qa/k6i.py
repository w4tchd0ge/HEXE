"""K6 attack types with Oracle sets."""
import sys as _s, os as _o
_a = _s.argv; exec(open(_o.path.join(_o.path.dirname(_o.path.abspath(_a[0])), "k6lib.py")).read()); sys.argv = _a
def brief(s, n=16): print("\n".join(l.rstrip()[:165] for l in scr(s).splitlines()[:n] if l.strip("┃│ ")), flush=True)
ID = re.compile(r"[0-9a-v]{20}[0-9a-z]{13}")
def atype_to(s, n):
    x, y = s.scr.find("Attack ‹"); s.send(clk(x + 9, y), .8)
    for _ in range(n): s.send(RIGHT, .4)
def setcount(s, count):
    s.send(DOWN, .2); s.send(b"\r", .2); s.send(b"\x01", .1); s.send(str(count).encode(), .1); s.send(b"\r", .3); s.send(UP, .2)
def oracle_set(s, idx, count):
    payloads_view(s)
    for _ in range(10): s.send(UP, .05)
    for _ in range(idx): s.send(RIGHT, .2)       # Set row
    s.send(DOWN, .2)
    for _ in range(6): s.send(RIGHT, .15)
    setcount(s, count)
def runone(name, n, setup, expect_reqs, check_fn):
    k = KK(mod=1, delay=0); s = k.start(40, 140)
    try:
        consent_on(s); to_ritual(k, s); two_pos(s); atype_to(s, n); print(name, [l[80:140] for l in scr(s).splitlines() if "Positions ·" in l]); 
        setup(s); base = k.nreq()
        show(s, name + " payloads") if os.environ.get("V") else None
        go(s); s.pump(2.5)
        reqs = open(k.olog, errors="replace").read().split("=== ")[2:]
        print(name, "requests sent:", len(reqs), "expected", expect_reqs)
        check(name + ": request count", len(reqs) == expect_reqs, len(reqs))
        check_fn(reqs)
        brief(s, 14)
        t = scr(s); m = re.search(r"Results · .*|(\d+)/(\d+) · (\w+)", t); print(m and m.group(0))
        check(name + ": alive", s.alive())
    finally:
        s.send(b"\x11", .2); s.send(b"\x11", .2); k.close()
def req_line_ids(r):
    head = r.split("--body(")[0]; return ID.findall(r.splitlines()[0]), ID.findall(head.split("\n",1)[1])
# sniper: 2 positions x 3 -> 6 ; one id per request
def ck_sniper(reqs):
    allids = [i for r in reqs for i in sum(req_line_ids(r), [])]
    check("sniper: one id per request, all distinct", all(len(sum(req_line_ids(r), [])) == 1 for r in reqs) and len(set(allids)) == len(reqs), allids)
runone("sniper", 0, lambda s: oracle_set(s, 0, 3), 6, ck_sniper)
def ck_ram(reqs):
    ok = all(len(a) == 1 and len(b) == 1 and a[0] == b[0] for a, b in map(req_line_ids, reqs)); ids = {req_line_ids(r)[0][0] for r in reqs if req_line_ids(r)[0]}
    check("ram: same payload in both positions, distinct per request", ok and len(ids) == len(reqs), [req_line_ids(r) for r in reqs])
runone("battering-ram", 1, lambda s: oracle_set(s, 0, 3), 3, ck_ram)
def setup_pf(s): oracle_set(s, 0, 4); oracle_set_second(s)
def oracle_set_second(s):
    payloads_view(s); [s.send(UP, .05) for _ in range(10)]; s.send(RIGHT, .3); s.send(DOWN, .2)
    for _ in range(6): s.send(RIGHT, .15)
    setcount(s, 4)
def ck_pf(reqs):
    ok = all(len(a) == 1 and len(b) == 1 and a[0] != b[0] for a, b in map(req_line_ids, reqs))
    ids = [i for r in reqs for i in sum(req_line_ids(r), [])]
    check("pitchfork: two different payloads per request, all distinct", ok and len(set(ids)) == 8, (ok, len(set(ids))))
runone("pitchfork", 2, setup_pf, 4, ck_pf)
def setup_cb(s): oracle_set(s, 0, 3); payloads_view(s); s.send(RIGHT, .3); s.send(b"\x1b[B", .2); s.send(b"\r",.2)
def ck_cb(reqs):
    ids = [i for r in reqs for i in sum(req_line_ids(r), [])]
    check("cluster bomb: 3x4 = 12 requests, oracle ids distinct", len(set(ids)) >= 12, len(set(ids)))
def setup_cb2(s):
    oracle_set(s, 0, 3)
    payloads_view(s); [s.send(UP, .05) for _ in range(10)]; s.send(RIGHT, .3); s.send(DOWN, .2); s.send(DOWN, .2); s.send(b"\r", .3)
    for w in ["a", "b", "c", "d"]: s.send(w.encode() + b"\r", .2)
    s.send(b"\r", .3)
runone("cluster-bomb", 3, setup_cb2, 12, ck_cb)
print("FAILS:", [n for n, ok in RES if not ok])
