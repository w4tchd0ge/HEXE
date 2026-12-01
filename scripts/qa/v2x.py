import sys, os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v2lib.py")).read())
s = boot(40, 120, nfind=2)
time.sleep(2.5)
sh(s, "start", (2, 9))
s.send(b"\x1b[3~", .6); sh(s, "Del asks", (8, 30)); print(status(s))
s.send(b"\x1b", .4); sh(s, "cancel", (2, 9))
s.send(b"\x1b[3~", .6); s.send(b"\x1b[3~", .8); sh(s, "Del Del deletes", (2, 9)); print(status(s))
s.send(b"\x1b[3~", .6); s.send(b"y", .8); sh(s, "Del y deletes", (2, 12)); print(status(s))
# mouse: list right-click menu on empty list
rclick(s, 20, 8); sh(s, "empty list menu", (2, 20))
s.send(ESC, .3)
s.send(b"\x0e", .5); sh(s, "ctrl+n", (2, 9))
s.kill()
