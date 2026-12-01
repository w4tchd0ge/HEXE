import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r3lib.py")).read())
s = boot(paths=["/lines.txt", "/hexbin.bin", "/ok.png"], rows=40, cols=120)
def cp(label, fn, key=CTRL_C):
    n = len(s.raw); fn(); s.send(key, .5); print(label, osc52(s.raw[n:]), "|", s.sc.lines()[-1].strip()[-60:])
# hidden editor selection in Raw, then switch to Render
sel(s, 0); s.pump(.5)
m = find_marker(s, "line03", xmin=60); drag(s, m[0], m[1], m[0] + 12, m[1])
print("raw sel status:", s.sc.lines()[38][60:])
s.send(ALT_R, 1.0)
cp("ctrl+c in Render with no render selection (hidden raw sel exists):", lambda: None)
# right-click menu in Render, nothing selected
s.click(80, 30, b=2, t=.6); print(pane(s, 20, 40, 60)); s.send(b"\x1b", .3)
# select in render, right click inside and Copy
m = find_marker(s, "line03", xmin=60); drag(s, m[0] + 1, m[1], m[0] + 8, m[1])
n = len(s.raw); s.click(m[0] + 3, m[1], b=2, t=.6)
lines = s.sc.lines(); print(pane(s, 22, 40, 60))
cy = [i for i, l in enumerate(lines) if "Copy" in l]
print("copy rows", cy)
if cy:
    x = lines[cy[0]].index("Copy") + 1
    s.click(x + 1, cy[0] + 1, t=.6); print("menu copy ->", osc52(s.raw[n:]))
# hex dump
sel(s, 1); s.pump(1.0)
print(pane(s, 23, 30, 60))
m = find_marker(s, "00000010", xmin=60)
n = len(s.raw); drag(s, m[0] + 2, m[1], m[0] + 6, m[1] + 1); s.send(CTRL_C, .5)
print("hex drag across wrapped row:", osc52(s.raw[n:]))
n = len(s.raw)
for _ in range(3): s.click(m[0] + 12, m[1], t=.05)
s.send(CTRL_C, .5); print("hex triple:", osc52(s.raw[n:]))
n = len(s.raw); s.dbl(m[0] + 12, m[1]); s.send(CTRL_C, .5); print("hex dbl:", osc52(s.raw[n:]))
n = len(s.raw); s.send(CTRL_A, .3); s.send(CTRL_C, .5); c = osc52(s.raw[n:]); print("hex ctrl+a:", [len(x) for x in c], c[0][:80] if c else None, c[0].count(b"\n") if c else None)
# picture
sel(s, 2); s.pump(1.5)
cp("press/drag on picture then ctrl+c:", lambda: drag(s, 70, 28, 100, 34))
n = len(s.raw); s.click(90, 30, b=2, t=.6); print(pane(s, 22, 40, 60)); s.send(b"\x1b", .3)
cp("ctrl+a on picture:", lambda: None, CTRL_A)
cp("ctrl+c on picture after ctrl+a:", lambda: None)
print("alive", s.alive())
s.kill()
