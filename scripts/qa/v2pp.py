import sys, os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v2lib.py")).read())
fresh()
s = mk(40, 120)
s.send(b"\x10", .5); s.send(b"finding", .6); sh(s, "palette finding", (2, 40))
s.send(ESC, .3)
s.send(b"?", .6); 
t = s.text(); print("help mentions Alt+F:", "Alt+F" in t, "Create finding" in t)
s.kill()
