import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from J2_lib import *
cols, rows = int(sys.argv[1]), int(sys.argv[2])
h = H(cols, rows)
h.resize(cols, rows)
h.keys("C-p"); h.lit("settings"); h.keys("Enter")
h.keys("Down", t=.1)
print(h.n, h.d)
