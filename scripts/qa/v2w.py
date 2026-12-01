import sys, os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v2lib.py")).read())
s = boot(40, 120, nfind=1)
time.sleep(2.5)
# tag F-1 via detail
s.send(b"\t", .3)
for i in range(7): s.send(b"\x1b[B", .12)
s.send(b"\r", .3); s.send(b"auth sqli", .2); s.send(b"\r", .6)
s.send(b"\x1b[Z", .4)  # back to list
s.send(b"n", .6)       # new finding
s.send(b"\x15Reflected XSS", .3); s.send(b"\r", .6); s.send(b"\x1b[Z", .4)
sh(s, "after n", (2, 14)); print(status(s))
s.send(b"/", .3); sh(s, "filter open", (2, 6)); print(status(s))
s.send(b"tag:auth", .8); sh(s, "tag:auth", (2, 9)); print(status(s))
s.send(b"\r", .4); sh(s, "applied", (2, 9)); print(status(s))
s.send(b"/", .2); s.send(b"\x15host:127.0", .8); s.send(b"\r", .4); sh(s, "host:127.0", (2, 9))
s.send(b"/", .2); s.send(b"\x15host:nomatch", .8); s.send(b"\r", .4); sh(s, "host:nomatch", (2, 20))
s.send(b"x", .5); sh(s, "x clears", (2, 9))
s.send(b"/", .2); s.send(b"\x15" + b"%_'\";--\x1b[200~", .6); sh(s, "weird", (2, 9)); s.send(b"\x1b", .3)
sh(s, "esc", (2, 9))
# delete
s.send(b"\x1b[3~", .5); sh(s, "Del asks", (2, 24)); print(status(s))
s.send(b"\x1b", .4); sh(s, "cancel", (2, 9))
s.send(b"\x1b[3~", .5); s.send(b"y", .6); sh(s, "y deletes", (2, 9)); print(status(s))
s.kill()
