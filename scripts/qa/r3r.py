import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r3lib.py")).read())
CPAL = b"\x1b[112;6u"
s = boot(paths=["/lines.txt", "/lines2.txt"], rows=40, cols=120)
def tab(name):
    l = s.sc.lines()[0]
    if name not in l: s.click(2, 1, t=.4); l = s.sc.lines()[0]
    s.click(l.index(name) + 2, 1, t=.8)
def pal(q, n=1):
    s.send(CPAL, .5); s.send(q, .5)
    if n: print(pane(s, 3, 3 + n)); 
    s.send(b"\r", .7)
sel(s, 0); pal("send response to comparer", 0)
sel(s, 1); pal("send response to comparer", 0)
tab("Comparer"); s.click(30, 3, t=.5); s.click(100, 4, t=1.0); print(pane(s, 1, 40))
s.send(b"\x1bw", 1.0); print(pane(s, 13, 40))
e6_at(s, "comparer diff item1", "line01", 58, dx0=5, dx1=18, dy=2)
e6_at(s, "comparer diff item2", "line04", 118, xmin=60, dx0=5, dx1=18, dy=2)
s.kill()
