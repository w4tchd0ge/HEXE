import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r3lib.py")).read())
s = boot(paths=["/lines.txt", "/hexbin.bin"], rows=40, cols=120)
sel(s, 0); s.pump(.8)
def clip(fn, key=CTRL_C):
    n = len(s.raw); fn(); s.send(key, .5); return osc52(s.raw[n:]), s.sc.lines()[-1].strip()[:100]
print("dbl on 'alpha':", clip(lambda: s.dbl(72, 30)))
print("dbl on 'beta':", clip(lambda: s.dbl(78, 31)))
print("dbl on cookie=abc123xyz value:", clip(lambda: s.dbl(100, 32)))
print("dbl on header value 'text/plain':", clip(lambda: s.dbl(75, 27)))
def triple():
    for _ in range(3):
        os.write(s.fd, b"\x1b[<0;80;31M"); s.pump(.03); os.write(s.fd, b"\x1b[<0;80;31m"); s.pump(.03)
    s.pump(.3)
print("triple line31:", clip(triple))
print("ctrl+a:", [ (len(c), c[:40], c[-30:]) for c in clip(lambda: None, CTRL_A)[0:1] ])
n = len(s.raw); s.send(CTRL_A, .3); s.send(CTRL_C, .5); c = osc52(s.raw[n:]); print("ctrl+a then ctrl+c len", [len(x) for x in c], "status", s.sc.lines()[-1].strip()[:80])
# drag past bottom edge to scroll
n = len(s.raw)
os.write(s.fd, b"\x1b[<0;70;31M"); s.pump(.1)
for i in range(6): os.write(s.fd, b"\x1b[<32;70;40M"); s.pump(.15)
s.pump(1.0)
os.write(s.fd, b"\x1b[<0;70;40m"); s.pump(.3)
print(pane(s, 23, 40, 60))
s.send(CTRL_C, .5); c = osc52(s.raw[n:]); print("edge drag clip lines:", [x.count(b"\n") for x in c], [x[:30] for x in c], [x[-40:] for x in c])
# right click menu copy
sel(s, 0); 
os.write(s.fd, b"\x1b[<0;70;31M"); s.pump(.05); os.write(s.fd, b"\x1b[<32;85;31M"); s.pump(.05); os.write(s.fd, b"\x1b[<0;85;31m"); s.pump(.2)
n = len(s.raw)
s.click(75, 31, b=2, t=.6); print(pane(s, 27, 40, 55))
s.kill()
