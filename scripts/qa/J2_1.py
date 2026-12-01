import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from J2_lib import *
h = H()
h.keys("C-p"); h.lit("settings"); h.keys("Enter")
h.show("settings")
