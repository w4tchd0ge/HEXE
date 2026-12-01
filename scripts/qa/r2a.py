import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r2lib.py")).read())
s = boot(paths=("/json","/gzip","/html"))
sh(s, "history")
s.click(30, 6); sh(s, "row1")
s.send(ALT_R, .8); sh(s, "alt+r")
s.send(ALT_R, .6); sh(s, "alt+r again")
