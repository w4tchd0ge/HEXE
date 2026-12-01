"""K6: hits that land before the row result (slow origin, delay 0); multi-hit formatting; no double counting."""
import sys as _s, os as _o
_a = _s.argv; exec(open(_o.path.join(_o.path.dirname(_o.path.abspath(_a[0])), "k6lib.py")).read()); sys.argv = _a
def hit(k, pid, kind="dns"):
    it = {"protocol": kind, "remote-address": "192.0.2.5", "timestamp": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())}
    if kind == "dns": it.update({"q-type": "A", "raw-request": ";; Q\n;%s. IN A\n" % pid, "raw-response": ""})
    else: it.update({"raw-request": "GET / HTTP/1.1\r\nHost: %s\r\n\r\n" % pid, "raw-response": "HTTP/1.1 200 OK\r\n\r\n"})
    ctl(k.mport, "/_hit", {"id": pid, "interaction": it, "full": pid})
k = KK(mod=1, delay=0); s = k.start(40, 140)
try:
    consent_on(s); to_ritual(k, s, "/slow?q=abc"); one_pos(s); set_type_oracle(s, 24)
    go(s); s.pump(3)
    L = scr(s).splitlines(); rows = [l for l in L if re.search(r"^[┃│] [▸ ]\s*\d+ \S+\.localhost", l)]
    withhit = [l for l in rows if re.search(r"\d+ (DNS|HTTP)", l)]
    print("rows", len(rows), "with hits", len(withhit)); print("\n".join(l[:150] for l in L[3:8]))
    bad = [l[70:110] for l in rows if not re.search(r" 1 (DNS|HTTP)", l)]
    check("pre-result hits counted once each (all rows show 1)", len(rows) > 0 and not bad, bad)
    s.send(b"\x1bC", .8); check("tab badge says 24", "Interactions 24" in scr(s), scr(s).splitlines()[1][:60])
    s.send(b"\x1b4", .8)
    pid = re.search(r"([0-9a-v]{20}[0-9a-z]{13})", scr(s).splitlines()[6]).group(1)
    hit(k, pid, "dns"); hit(k, pid, "dns"); hit(k, pid, "http"); s.pump(3)
    print(scr(s).splitlines()[6][:130])
    check("row 1 shows 4 total (1 earlier + 3 new)", re.search(r" 4 .*(DNS|HTTP)", scr(s).splitlines()[6]) is not None, scr(s).splitlines()[6][60:120])
    s.send(b"\x1bC", .5); s.send(b"\x1b[15~", 2); s.send(b"\x1b4", .8)
    print("after F5 poll in oracle:", scr(s).splitlines()[6][60:130])
    hit(k, "z" * 33); s.pump(2); check("alive", s.alive())
finally:
    s.send(b"\x11", .2); s.send(b"\x11", .2); k.close()
print("FAILS:", [n for n, ok in RES if not ok])
