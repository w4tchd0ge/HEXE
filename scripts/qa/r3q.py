import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r3lib.py")).read())
s = boot(paths=["/lines.txt"], rows=40, cols=120)
def tab(name): s.click(s.sc.lines()[0].index(name) + 2, 1, t=.8)
tab("Logger"); print(pane(s, 1, 40))
s.click(30, 6, t=.8); print(pane(s, 1, 40))
tab("Comparer"); print(pane(s, 1, 40))
tab("Findings"); print(pane(s, 1, 40))
s.kill()
