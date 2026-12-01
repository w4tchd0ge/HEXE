exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L6_lib.py")).read())
import time
show(h, 3, 8, "10k table")
t0 = time.time()
h.send(b"/", .1)
for ch in "status:4 type:html zz size:!1 words:>1 api".encode(): h.send(bytes([ch]), .0)
h.pump(1.0); show(h, 3, 8, "rapid typed"); print("alive", h.alive(), time.time() - t0)
h.send(b"\x1b", .3)
f("status:404"); h.send(b"g", .5); show(h, 3, 8, "grouped 404")
t0 = time.time(); h.send(b" ", 1.0); print("space group", time.time() - t0); show(h, 3, 6, "marked group")
for (r, c) in ((15, 60), (8, 20), (60, 200), (24, 80), (5, 10), (40, 120)):
    h.size(r, c); h.sc.resize(r, c); h.pump(.6); print("resize", r, c, "alive", h.alive())
show(h, 1, 40, "after resizes")
h.send(b"\x1bM", .3)
rm = h.click(20, 7, b=2, t=.6)
for xx, yy in h.find(r"Replay \d+ marked"): print("replay item", xx, yy); h.click(xx + 1, yy, t=.8); break
show(h, 14, 27, "huge confirm"); print(h.lines()[-1])
h.send(b"\x1b", .3)
print("rss MB", h.rss() / 1e6 if h.rss() else None, "alive", h.alive())
