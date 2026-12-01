#!/usr/bin/env python3
"""H3: sizes, 50+ items cap, quit during compute, rapid input."""
import sys, os, time, random
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "h3lib.py")).read())
s = S(24, 80)
s.send(ALT("8"), .6); s.click(5, 4)
A = "GET /account?id=17 HTTP/1.1\r\nHost: shop.test\r\nCookie: s=abc123\r\n\r\n"
B = "GET /account?id=18 HTTP/1.1\r\nHost: shop.test\r\nCookie: s=zz9\r\nX-Extra: 1\r\n\r\n"
s.paste(A); s.paste(B); s.send(ALT("w"), .6)
for (r, c) in [(16, 60), (8, 20), (15, 40), (60, 200), (3, 10), (1, 1), (24, 80)]:
    s.size(r, c); s.pump(.6)
    ok = s.alive()
    print("=== %dx%d alive=%s" % (c, r, ok))
    if r >= 8 or c >= 30:
        for l in s.sc.lines(): print(l[:c])
    s.send(RIGHT_ALT, .2); s.send(ALT("t"), .2); s.send(ALT("t"), .2)
    if not ok: break
print("alive after sizes", s.alive())
s.show("back to 80x24")
# 50+ items
s.click(5, 4)
for i in range(55):
    s.paste("item number %d\r\nbody %s\r\n" % (i, "z" * i), .08)
s.pump(.5)
s.show("55 items")
check("alive after 55 pastes", s.alive())
s.send("G", .3); s.show("G")
s.send("g", .3)
print([l for l in s.sc.lines()[2:9]])
# rapid input
t0 = time.time()
data = b"".join(random.choice([b"j", b"k", b"\t", ALT("w"), ALT("b"), ALT("t"), RIGHT_ALT, LEFT_ALT, b"\x1b[5~", b"\x1b[6~", b"g", b"G"]) for _ in range(3000))
os.write(s.fd, data); s.pump(3)
check("alive after 3000 random keys", s.alive())
s.send("\x1b[112;6u", .4); s.send("Clear Comparer", .4); s.send("\r", .6); print(s.sc.lines()[-1])
# resize storm
for i in range(40): s.size(random.randint(5, 50), random.randint(15, 160)); s.pump(.03)
s.size(24, 80); s.pump(.5)
check("alive after resize storm", s.alive())
s.show("after storm")
s.kill()
