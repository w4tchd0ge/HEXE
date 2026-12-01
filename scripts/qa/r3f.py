import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r3lib.py")).read())
CPAL = b"\x1b[112;6u"
def last(s, n=3): return [l for l in s.sc.lines()[-n:]]
def foot(s): return [l.strip("│ ") for l in s.sc.lines() if "px" in l and "·" in l and "Request" not in l][-1:]
s = boot(paths=["/ok.png"], rows=40, cols=120, extra_cfg='# my comment\n[render]\nprotocol = "kitty"\n')
sel(s, 0); s.send(ALT_R, 1.5)
print(foot(s))
# click footer protocol part
x = [l for l in s.sc.lines() if "builtin · kitty" in l][0].index("builtin · kitty") + 3
y = [i for i, l in enumerate(s.sc.lines()) if "builtin · kitty" in l][0] + 1
for i in range(7):
    s.click(x, y, t=1.0); print("click", i, foot(s), last(s, 1)[0][:120])
# palette: cycle protocol
s.send(CPAL, .5); s.send("image protocol", .5); s.send(b"\r", .8); print("palette cycle", foot(s), last(s, 1)[0][-70:])
s.send(CPAL, .5); s.send("image backend", .5); s.send(b"\r", .8); print("backend cycle", foot(s), last(s, 1)[0][-70:])
print(pane(s, 23, 26, 60))
s.send(CPAL, .5); s.send("backend and protocol as", .5); s.send(b"\r", .8); print("save", last(s, 1)[0][-70:])
print(open(cfgpath()).read())
s.kill()
