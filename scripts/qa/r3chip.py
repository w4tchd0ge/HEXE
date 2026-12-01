import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r3lib.py")).read())
s = boot(paths=["/lines.txt"], rows=40, cols=120)
sel(s, 0); s.send(ALT_R, 1.0)
x, y = find_marker(s, "Raw", xmin=60)
print("chips at", x, y, s.sc.lines()[y - 1][x - 1:x + 12])
n = len(s.raw)
# press on the Raw chip, drag down into text, release elsewhere
drag(s, x + 1, y, x + 5, y + 6)
print(pane(s, 23, 27, 60))
s.send(CTRL_C, .4); print("clip after chip-drag:", osc52(s.raw[n:]), s.sc.lines()[-1].strip()[-50:])
# press on header notice line (Other · Decoded body)
drag(s, 70, 24, 90, 26); s.send(CTRL_C, .4); print("header-row drag copy:", osc52(s.raw[n:]), s.sc.lines()[-1].strip()[-50:])
# drag starting outside pane (on border) / left pane
drag(s, 30, 30, 100, 33); s.send(CTRL_C, .4); print("drag started in request pane:", osc52(s.raw[n:])[-1:] , s.sc.lines()[-1].strip()[-50:])
s.kill()
