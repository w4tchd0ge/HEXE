import sys, os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v2lib.py")).read())
fresh()
s = mk(40, 120)
s.send(b"\x1bC", .8); sh(s, "oracle", (1, 40)); print(status(s))
s.send(ALT_F, .5); print(status(s))
s.kill()
