"""K6: Type by Enter / double-click / mouse; Custom data by Enter/click; no-oracle row toast; rapid jumps; sizes."""
import sys as _s, os as _o
_a = _s.argv; exec(open(_o.path.join(_o.path.dirname(_o.path.abspath(_a[0])), "k6lib.py")).read()); sys.argv = _a
def tp(s): 
    m = re.search(r"Type\s+‹ ([^›]*) ›", scr(s)); return m and m.group(1).strip()
def cd(s):
    m = re.search(r"Custom data\s+‹ ([^›]*) ›", scr(s)); return m and m.group(1).strip()
k = KK(mod=2); s = k.start(40, 140)
try:
    consent_on(s); to_ritual(k, s); one_pos(s); payloads_view(s)
    x, y = s.scr.find("Type  "); print("Type row", x, y, tp(s))
    # mouse: click on the value cycles / selects?
    n = 0
    for i in range(8):
        s.send(clk(x + 20, y), .4); print(" click ->", tp(s))
    # Enter on Type
    for _ in range(10): s.send(UP, .03)
    s.send(DOWN, .2)
    for i in range(3): s.send(b"\r", .4); print(" Enter ->", tp(s))
    # double click
    for i in range(3): s.send(clk(x + 20, y) + clk(x + 20, y), .5); print(" dblclick ->", tp(s))
    # go to oracle type: Left from simple list wraps?
    while tp(s) != "Simple list": s.send(RIGHT, .2)
    s.send(LEFT, .3); print("Left from Simple list ->", tp(s))
    while tp(s) != "Oracle payloads": s.send(RIGHT, .2)
    s.send(RIGHT, .3); print("Right from Oracle ->", tp(s))
    s.send(LEFT, .3); print("Left ->", tp(s), "(want Oracle)")
    # Custom data: Enter, click, Right, Left
    s.send(DOWN, .2); s.send(DOWN, .2); print("custom:", cd(s))
    s.send(b"\r", .3); print(" Enter ->", cd(s)); s.send(b" ", .3); print(" Space ->", cd(s)); s.send(RIGHT, .3); print(" Right ->", cd(s)); s.send(LEFT, .3); print(" Left ->", cd(s))
    x2, y2 = s.scr.find("Custom data"); s.send(clk(x2 + 20, y2), .4); print(" click ->", cd(s)); s.send(clk(x2 + 20, y2) + clk(x2 + 20, y2), .5); print(" dbl ->", cd(s))
    # switching away and back keeps fields? set count 7
    for _ in range(10): s.send(UP, .03)
    s.send(DOWN, .1); s.send(DOWN, .2); s.send(b"\r", .2); s.send(b"\x01", .1); s.send(b"7", .1); s.send(b"\r", .4)
    s.send(UP, .2); s.send(RIGHT, .3); print("away:", tp(s)); s.send(LEFT, .3); print("back:", tp(s), [l[2:40] for l in scr(s).splitlines() if "Count" in l])
    # Esc cancels count edit
    check("fields kept when switching away and back", any("7" in l for l in scr(s).splitlines() if "Count" in l))
    # no-oracle row toast: switch to Simple list with items, run, press i
    for _ in range(10): s.send(UP, .03)
    s.send(DOWN, .1)
    while tp(s) != "Simple list": s.send(RIGHT, .2)
    s.send(DOWN, .2); s.send(b"\r", .3); s.send(b"p1\rp2\r\r", .4)
    go(s); s.send(b"g", .3); s.send(b"i", .8); print("simple list row `i` ->", scr(s).splitlines()[-1][60:].strip())
    check("no Interactions column for non-oracle attacks", "Interactions" not in scr(s).splitlines()[5] and "hits" not in scr(s).splitlines()[3], scr(s).splitlines()[5][:120])
    print("\n".join(l[:150] for l in scr(s).splitlines()[3:9]))
    check("toast for non-oracle row", "No Oracle payload" in scr(s))
finally:
    s.send(b"\x11", .2); s.send(b"\x11", .2); k.close()
print("FAILS:", [n for n, ok in RES if not ok])
