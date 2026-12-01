import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r3lib.py")).read())
open(FX + "/t300k.txt", "w").write("".join("line%06d alpha=beta; cookie=abc123xyz\n" % i for i in range(8000)))
s = boot(paths=["/t300k.txt", "/b64k.bin"], rows=40, cols=120, env={"DISPLAY": "", "WAYLAND_DISPLAY": ""})
sel(s, 0); s.click(80, 30, t=.5)
for mode in ("raw", "render"):
    if mode == "render": s.send(ALT_R, 1.5); s.click(80, 30, t=.5)
    n = len(s.raw); s.send(CTRL_A, .8); s.send(CTRL_C, .4)
    print(mode, "toast:", s.sc.lines()[-1].strip()[-70:], "| osc52", [len(x) for x in osc52(s.raw[n:])])
sel(s, 1); s.click(80, 30, t=.5)
n = len(s.raw); s.send(CTRL_A, .8); s.send(CTRL_C, .4)
print("hex render toast:", s.sc.lines()[-1].strip()[-70:], "| osc52", [len(x) for x in osc52(s.raw[n:])])
s.kill()
