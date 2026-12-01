import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r3lib.py")).read())
names = sys.argv[1].split(",")
s = boot(paths=["/" + n for n in names], rows=40, cols=120)
sh(s, "t", (3, 16))
s.kill()
