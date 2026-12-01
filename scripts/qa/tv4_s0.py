import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from tv4lib import *
a = App("t0", port=18601)
a.start(4)
print(a.screen())
a.kill()
