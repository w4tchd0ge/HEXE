import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r3lib.py")).read())
CPAL = b"\x1b[112;6u"
s = boot(paths=["/lines.txt", "/lines2.txt"], rows=40, cols=120)
def tab(name):
    l = s.sc.lines()[0]
    if name not in l: s.click(2, 1, t=.4); l = s.sc.lines()[0]
    s.click(l.index(name) + 2, 1, t=.8)
# Findings from selected request (Alt+F)
sel(s, 0); s.send(b"\x1bf", 1.2); s.send(b"\x1bF", 1.0); print(pane(s, 1, 40))
s.click(80, 14, t=1.0); print(pane(s, 1, 40))
e6_at(s, "findings evidence viewer (request)", "Host:", 118, xmin=60, dx0=2, dx1=14, dy=2)
x, y = find_marker(s, "Response", xmin=60); print("chip at", x, y)
s.click(x + 2, y, t=.8)
print(pane(s, 22, 40, 60))
e6_at(s, "findings evidence viewer (response)", "line01", 118, xmin=60)
s.dbl(find_marker(s, "line03", xmin=60)[0] + 8, find_marker(s, "line03", xmin=60)[1], t=.3)
n = len(s.raw); s.send(CTRL_C, .4); print("dbl click:", osc52(s.raw[n:]))
m = find_marker(s, "line04", xmin=60); n = len(s.raw)
for _ in range(3): s.click(m[0] + 8, m[1], t=.05)
s.send(CTRL_C, .4); print("triple click:", osc52(s.raw[n:]))
s.kill()
