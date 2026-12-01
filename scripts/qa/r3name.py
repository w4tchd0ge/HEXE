import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r3lib.py")).read())
s = boot(paths=["/ok.png"], rows=40, cols=120, extra_cfg='[render]\nprotocol = "kitty"\n')
sel(s, 0); s.send(ALT_R, 1.5)
x, y = find_marker(s, "Image ▸", xmin=60)
for i in range(4):
    n = len(s.raw)
    s.click(x + 2, y, t=1.2)
    seg = s.raw[n:]
    print("click", i, s.sc.lines()[y - 1][60:100].strip(), "| delete", len(re.findall(rb"\x1b_Ga=d,d=I", seg)), "transmit", seg.count(b"\x1b_Ga=T"))
print(pane(s, 23, 30, 60))
# chip clicks
x, y = find_marker(s, "Raw", xmin=60); s.click(x + 1, y, t=.8); print("Raw chip ->", s.sc.lines()[y][60:100].strip())
x, y = find_marker(s, "Render", xmin=60); s.click(x + 1, y, t=1.0); print("Render chip ->", s.sc.lines()[y][60:100].strip())
s.kill()
