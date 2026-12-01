"""K6 notes in Oracle payload list, custom data, all attack types."""
import sys as _s, os as _o
_a = _s.argv; exec(open(_o.path.join(_o.path.dirname(_o.path.abspath(_a[0])), "k6lib.py")).read()); sys.argv = _a
def brief(s, n=16): print("\n".join(l.rstrip()[:165] for l in scr(s).splitlines()[:n] if l.strip("┃│ ")), flush=True)
k = KK(mod=2, delay=0); s = k.start(40, 140)
try:
    consent_on(s); to_ritual(k, s); one_pos(s); set_type_oracle(s, 6, custom=True)
    show(s, "custom on")
    go(s); s.pump(2)
    brief(s, 12)
    s.send(b"\x1bC", .8)
    p = s.scr.find("Payloads"); s.send(clk(p[0] + 1, p[1]), .8); show(s, "oracle payloads view")
    notes = re.findall(r"Ritual #\d+ · request \d+", scr(s)); print("notes:", notes)
    check("notes read 'Ritual #N · request n' for 6 payloads", len(notes) == 6, notes)
    nums = [int(n.split()[-1]) for n in notes]; check("request numbers 1..6", sorted(nums) == [1,2,3,4,5,6], nums)
finally:
    s.send(b"\x11", .2); s.send(b"\x11", .2); k.close()
