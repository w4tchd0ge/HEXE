import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "R4_lib.py")).read())
pg = sys.argv[1]
rows = int(sys.argv[2]) if len(sys.argv) > 2 else 24
cols = int(sys.argv[3]) if len(sys.argv) > 3 else 80
s = r4boot([pg], rows, cols)
sh(s, "history")
sel(s, 0)
s.send(ALT_R, 2.0)
sh(s, "render " + pg)
print("leaks", leaks(s.raw))
s.kill()
