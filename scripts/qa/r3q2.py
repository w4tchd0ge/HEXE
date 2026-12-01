import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r3lib.py")).read())
s = boot(paths=["/ok.png"], rows=40, cols=120)
l = s.sc.lines()[0]
s.click(l.index("Transmuter") + 2, 1, t=.8)
s.click(30, 6, t=.4)
s.send(b"abc", .3)
s.send(b"\x11", .8)
print("dialog:", any("Quit" in x for x in s.sc.lines()), s.sc.lines()[-1].strip()[-80:])
s.send(b"\x11", .8)
print("after second ctrl+q: alive", s.alive())
s.kill()
