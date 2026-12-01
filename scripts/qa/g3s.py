import sys
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "g3lib.py")).read())
exec(open(HERE + "/g3common.py").read())
s = S(24, 80)
seed(s)
s.send(ALT("9"), .6)
r = s.find(r"/err")[0]
s.dbl(r[0], r[1]); print("dbl click ->", [l[:60] for l in s.sc.lines() if "▸ Request" in l or "▸ Response" in l])
s.click(r[0], 2 + 0)  # click border? just noise
# header sort
h = [p for p in s.find(r"Tool") if p[1] > 2][0]; print("Tool hdr", h)
s.click(h[0], h[1]); print("sort Tool:", [l[:40] for l in s.sc.lines() if "Tool" in l and "#" in l][0])
s.click(h[0], h[1]); print("again:", [l[:40] for l in s.sc.lines() if "Tool" in l and "#" in l][0]); print("\n".join(rows(s))[:300])
# header right click
s.click(h[0], h[1], b=2, t=.3); ln(s, 3, 20, "header menu"); s.send(b"\x1b", .3)
# wheel
s.wheel(20, 8, up=False, n=3); s.wheel(20, 8, up=True, n=3)
# pause toast at 80 cols
s.send("p", .3); s.send("p", .4); print("toast 80:", s.sc.lines()[-1])
curl(s, "/n1")
s.send("p", .3); curl(s, "/n2"); s.send("p", .4); print("toast 80 with 1 left out:", s.sc.lines()[-1])
print(title(s))
# 'N new' badge: scroll up, then add traffic
s.send(b"\x1b[H", .3); curl(s, "/b1"); curl(s, "/b2"); curl(s, "/b3")
print([l for l in s.sc.lines() if "new" in l])
done(s)
