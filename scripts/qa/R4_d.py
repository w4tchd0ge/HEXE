import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "R4_lib.py")).read())
# usage: R4_d.py rows cols page : heavy page, timing of render, responsiveness, tail of text, resize
rows, cols, pg = int(sys.argv[1]), int(sys.argv[2]), sys.argv[3]
s = r4boot([pg], rows, cols)
x0 = cols // 2 + 1
sel(s, 0, t=.6)
t0 = time.time()
s.send(ALT_R, .1)
while time.time() - t0 < 20 and "HTML text" not in s.text() and "failed" not in s.text():
    s.pump(.1)
print("render shown after %.1fs rss=%dKB" % (time.time() - t0, s.rss()))
s.pump(1)
resp(s, "TEXT " + pg, lo=15, x0=x0 - 1)
# responsiveness: press Down in history, time until UI redraws
t1 = time.time(); s.send(b"\x1b[6~", .05)
s.pump(.5)
print("pgdn ok; cpu%% %.0f" % cpu(s.pid, 1.0))
# F6 switch to source and back, time
for k in (b"\x1b[17~", b"\x1b[17~", b"\x1b[17~"):
    t1 = time.time(); s.send(k, .05)
    while time.time() - t1 < 15 and s.pump(.1) is not None and (b"Alt+N" not in s.raw[-4000:]): pass
    print("F6 -> %.1fs" % (time.time() - t1)); s.pump(.8)
    resp(s, "F6", lo=23, hi=26, x0=x0 - 1)
# resize
s.size(rows + 6, cols + 20); s.pump(1.0)
resp(s, "resized", lo=15, x0=(cols + 20) // 2)
s.size(rows, cols); s.pump(1.0)
print("leaks", leaks(s.raw), "alive", s.alive(), "rss", s.rss())
s.kill()
