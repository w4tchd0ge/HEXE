import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r3lib.py")).read())
with open(FX + "/big50.txt", "w") as f:
    line = "line of text 0123456789 alpha=beta\n"
    for _ in range((50 << 20) // len(line)): f.write(line)
s = boot(paths=["/big50.txt"], rows=40, cols=120, env={"DISPLAY": "", "WAYLAND_DISPLAY": ""})
sel(s, 0); s.pump(1.0); print("raw rss", s.rss())
s.send(ALT_R, 5.0); print("render rss", s.rss(), s.sc.lines()[24][60:100])
s.click(80, 30, t=.5)
t0 = time.time(); s.send(CTRL_A, 2.0); n = len(s.raw); s.send(CTRL_C, 0.4)
print("toast:", s.sc.lines()[-1].strip()[-60:], "rss", s.rss())
t0 = time.time(); s.send(b"\x1b[B", .1); drag(s, 70, 28, 90, 31); s.send(CTRL_C, .4)
print("responsive %.1fs" % (time.time() - t0), osc52(s.raw[n:]), s.alive(), "rss", s.rss())
for i in range(5): s.wheel(90, 30, up=False, n=20)
print("alive after scroll", s.alive(), "rss", s.rss())
os.remove(FX + "/big50.txt")
s.kill()
