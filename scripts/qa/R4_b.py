import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "R4_lib.py")).read())
# usage: R4_b.py rows cols page...   (each page: render text, Alt+N, F6, Alt+N, with leak + timing checks)
rows, cols = int(sys.argv[1]), int(sys.argv[2])
pages = sys.argv[3:]
s = r4boot(pages, rows, cols)
x0 = cols // 2 + 1
for i, pg in enumerate(pages):
    sel(s, i, t=.6)
    t0 = time.time()
    s.send(ALT_R, 1.5)
    resp(s, "TEXT " + pg, lo=15 if rows < 30 else 15, x0=x0)
    s.send(ALT_N, 1.2)
    resp(s, "after Alt+N " + pg, lo=15, x0=x0)
    s.send(b"\x1b[17~", 1.2)  # F6
    resp(s, "after F6 " + pg, lo=15, x0=x0)
    s.send(b"\x1b[17~", 1.2)
    resp(s, "after F6 #2 " + pg, lo=15, x0=x0)
    s.send(ALT_R, .5)
print("leaks", leaks(s.raw), "alive", s.alive())
s.kill()
