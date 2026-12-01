import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "R4_lib.py")).read())
# usage: R4_h.py page : UI responsiveness (palette overlay latency) while a heavy render runs
pg = sys.argv[1]
s = r4boot([pg], 30, 120)
sel(s, 0, t=.6)
s.send(ALT_R, .05)
for i in range(6):
    t = time.time()
    s.send(b"\x10", .01)  # ctrl+p palette
    ok = None
    while time.time() - t < 5:
        s.pump(.02)
        if "Palette" in s.text() or "palette" in s.text().lower().replace("^p palette", ""): ok = round(time.time() - t, 2); break
    print("palette latency", ok, "spinner" if "Rendering" in s.text() else "")
    s.send(b"\x1b", .3)
    s.pump(.3)
print("leaks", leaks(s.raw), "alive", s.alive())
s.kill()
