"""K6 jumps: i / right-click menu / click on count; payload notes; no-payload row toast."""
import sys as _s, os as _o
_a = _s.argv; exec(open(_o.path.join(_o.path.dirname(_o.path.abspath(_a[0])), "k6lib.py")).read()); sys.argv = _a
def brief(s, n=14): print("\n".join(l.rstrip()[:165] for l in scr(s).splitlines()[:n] if l.strip("┃│ ")), flush=True)
def back(s):
    p = s.scr.find("Ritual"); s.send(clk(p[0] + 2, 1), .8)
k = KK(mod=2, delay=0); s = k.start(40, 140)
try:
    consent_on(s); to_ritual(k, s); one_pos(s); set_type_oracle(s, 8)
    go(s); s.pump(2.5)
    # row 1 has hit (c even -> n odd). Select row 1 with click
    p = s.scr.find("1 DNS"); print("first hit cell", p)
    s.send(b"g", .3); s.send(b"i", 1.0); print("--- i on row 1"); brief(s, 12)
    check("i: filtered to 1 interaction", re.search(r"Interactions · 1 of 8", scr(s)) is not None or "1 of" in scr(s))
    back(s); print("--- back"); brief(s, 6)
    # menu
    s.send(b"g", .3); x, y = s.scr.find("200"); s.send(press(x, y, 2) + release(x, y, 2), .8); print("--- row menu"); brief(s, 30)
    mp = s.scr.find("Show Oracle interactions"); print("menu item at", mp)
    check("menu has Show Oracle interactions", mp is not None)
    if mp: s.send(clk(mp[0] + 3, mp[1]), 1.0); print("--- after menu"); brief(s, 10)
    back(s)
    # click on count
    p = s.scr.find("1 DNS") or s.scr.find("1 HTTP"); print("count at", p)
    s.send(clk(p[0] + 1, p[1]), 1.0); print("--- after click on count"); brief(s, 10)
    back(s)
    # row without a hit -> still a payload; filter is empty (documented?)
    # payloads view in Oracle
    s.send(b"\x1bC", .8)
    show(s, "alt+shift+c")
finally:
    s.send(b"\x11", .2); s.send(b"\x11", .2); k.close()
