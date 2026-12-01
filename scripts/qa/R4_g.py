import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "R4_lib.py")).read())
# usage: R4_g.py rows cols page : show state of the big page over time
rows, cols, pg = int(sys.argv[1]), int(sys.argv[2]), sys.argv[3]
s = r4boot([pg], rows, cols)
sel(s, 0, t=.6)
sh(s, "selected")
s.send(ALT_R, 1)
for i in range(4):
    sh(s, "t+%ds" % (i * 5), rows=(14, rows))
    s.pump(5)
s.kill()
