import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r3lib.py")).read())
s = boot(paths=("/ok.png", "/shapes.svg", "/text.svg"), rows=40, cols=120)
show_row(s,0); show_row(s,1); show_row(s,2)
print(len(s.raw), s.raw.count(b"\x1b_G"), s.raw.count(b"\x1bPq"))
s.kill()
