"""S2: 10k-host import responsiveness. S23_ID=t"""
import os, re, string
os.environ.setdefault("S23_ID", "t")
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "s23lib.py")).read())
s = boot(40, 120)
to_services(s)
t0 = time.time()
s.send(b"i", .4); s.paste((Q + "/big.xml").encode(), .3); s.send(ENTER, .1)
for i in range(120):
    s.pump(.5)
    if "Imported" in s.text() or "refused" in s.text().lower(): break
print("import took %.1fs" % (time.time() - t0), s.sc.lines()[-1][-60:].strip(), "| title:", s.sc.lines()[2][:40])
print("rss MB", s.rss())
# responsiveness while importing again? keys
t0 = time.time(); s.send(b"\x1b[F", .2); s.send(b"G", .2)
for _ in range(20): s.send(b"\x1b[6~", .05)
s.pump(1)
print("navigation ok; %.1fs" % (time.time() - t0)); sh(s, "end of list", (3, 12))
t0 = time.time()
s.send(b"/", .2); s.send(b"h9999.big", .2)
s.pump(1.0)
print("filter %.1fs" % (time.time() - t0)); sh(s, "filtered", (3, 10))
s.send(ESC, .3)
s.send(b"*", .5)
print("expand all, rss MB", s.rss())
sh(s, "expanded", (3, 8))
print("alive", s.alive())
# duplicate toast
s.send(b"i", .4); s.paste((Q + "/big.xml").encode(), .3); s.send(ENTER, 5)
print("dup:", s.sc.lines()[-1][-60:].strip())
