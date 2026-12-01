import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "R4_lib.py")).read())
# usage: R4_m.py page marker : time from resize until the render pane shows `marker` (reflowed)
pg, marker = sys.argv[1], sys.argv[2]
s = r4boot([pg], 24, 80)
sel(s, 0, t=.6)
s.send(ALT_R, 1.5)
print("before: marker visible:", marker in s.text())
for (r, c) in ((40, 200), (24, 80), (40, 200)):
    t = time.time()
    s.size(r, c)
    first_change = None
    ok = None
    prev = s.text()
    while time.time() - t < 3:
        s.pump(.02)
        cur = s.text()
        if first_change is None and cur != prev: first_change = round(time.time() - t, 2)
        if marker in cur and c == 200:
            ok = round(time.time() - t, 2); break
    print("resize to %dx%d: first screen change %s, reflowed marker at %s" % (c, r, first_change, ok))
    s.pump(.8)
print("leaks", leaks(s.raw), "alive", s.alive())
s.kill()
