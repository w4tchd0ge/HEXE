import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r3lib.py")).read())
s = boot(paths=["/lines.txt", "/lines2.txt"], rows=40, cols=120)
def tab(name):
    l = s.sc.lines()[0]
    if name not in l: s.click(2, 1, t=.4); l = s.sc.lines()[0]
    s.click(l.index(name) + 2, 1, t=.8)
tab("Logger"); s.click(30, 5, t=.8)
e6_at(s, "logger response", "line01", 118, xmin=60)
e6_at(s, "logger request", "Host:", 58, dx0=2, dx1=10, dy=1)
# render view in logger response?
s.send(ALT_R, 1.0); print(pane(s, 22, 40, 60))
s.kill()
