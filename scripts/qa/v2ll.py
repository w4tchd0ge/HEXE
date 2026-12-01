import sys, os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v2lib.py")).read())
s = boot(40, 120, nfind=15)
time.sleep(3)
# touch F-1: select, set title
s.click(10, 7 + 14 if False else 7)   # row 1 in list (F-15)
# go to bottom of list (F-1)
s.send(b"\x1b[F", .4)
s.send(b"\t", .3)
for i in range(20): s.send(b"\x1b[B", .05)
sh(s, "detail F-1", (2, 8))
# instead: use status change on F-1 via 's' menu
s.send(b"\x1b[Z", .3)
s.send(b"s", .4); s.send(b"\x1b[B\x1b[B", .2); s.send(b"\r", .6)
sh(s, "F-1 changed", (2, 8))
# back to proxy, history row, open picker via menu
s.send(b"\x1b2", .6); sh(s, "proxy?", (1,8))
s.click(30, 6); rclick(s, 30, 6); menu_click(s, "Add as evidence to"); sh(s, "picker", (3, 30)); print(status(s))
s.send(b"\x1b[B", .2); s.send(b"\r", .6); print(status(s), tool_of(s))
s.send(b"\x1b[Z", .0)
s.kill()
