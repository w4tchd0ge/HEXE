"""K6 live: interactions column, hits chip, sort, jump (i / menu / click), notes, hits after the attack ended."""
import sys as _s, os as _o
_a = _s.argv; exec(open(_o.path.join(_o.path.dirname(_o.path.abspath(_a[0])), "k6lib.py")).read()); sys.argv = _a
def brief(s, n=18): print("\n".join(l.rstrip()[:165] for l in scr(s).splitlines()[:n if n else None] if l.strip("┃│ ")), flush=True)
def rows(s):
    return [l for l in scr(s).splitlines() if re.search(r"^[┃│] [▸ ]\s*\d+ \S+\.localhost", l)]
def counts(s): return [bool(re.search(r"localhost\s+\d+\s+\d+ \d* ?(DNS|HTTP)", l)) for l in rows(s)]
k = KK(mod=2, delay=3); s = k.start(40, 140)
try:
    consent_on(s); to_ritual(k, s); one_pos(s); set_type_oracle(s, 12)
    go(s); print("--- right after finish"); brief(s, 22)
    n0 = sum(counts(s)); print("rows with hits at finish:", n0)
    s.pump(5); print("--- +5s"); brief(s, 22)
    n1 = sum(counts(s)); print("rows with hits later:", n1)
    check("hits arriving after the attack ended still count", n1 > n0 and n1 >= 5, (n0, n1))
    # hits chip click
    p = s.scr.find("hits"); print("hits chip at", p)
    s.send(clk(p[0] + 1, p[1]), .6); print("--- hits chip on"); brief(s, 22)
    r = rows(s); check("hits chip filters to rows with hits", r and all(c for c in counts(s)) and len(r) == n1, (len(r), n1))
    check("title shows n of m", re.search(r"Results · %d of 12" % n1, scr(s)) is not None)
    s.send(b"x", .5); check("x clears filters", len(rows(s)) == 12)
    # sort by Interactions
    p = s.scr.find("Interactions"); s.send(clk(p[0] + 2, p[1]), .6); print("--- sort Interactions 1 click"); brief(s, 22)
    c1 = counts(s); s.send(clk(p[0] + 2, p[1]), .6); print("--- 2 clicks"); brief(s, 22); c2 = counts(s)
    print("sorted most first:", c1, c2)
    # select row 1 and jump via i
    s.send(b"g", .3); r = rows(s); print("sel:", [l for l in scr(s).splitlines() if "▸" in l][:2])
    s.send(b"i", 1.0); print("--- after i"); brief(s, 24)
    check("i lands on Oracle", "Interactions" in scr(s) and "Oracle" in scr(s))
finally:
    s.send(b"\x11", .2); s.send(b"\x11", .2); k.close()
