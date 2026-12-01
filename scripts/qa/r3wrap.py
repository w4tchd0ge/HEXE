import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r3lib.py")).read())
open(FX + "/wrap.txt", "w").write("WRAPSTART " + "abcdefghij" * 14 + " WRAPEND\n" + "中文字符测试" * 10 + " CJKEND\nlast line\n")
s = boot(paths=["/wrap.txt"], rows=40, cols=120)
sel(s, 0); s.pump(.6)
def cp(label, fn):
    n = len(s.raw); fn(); s.send(CTRL_C, .5); c = osc52(s.raw[n:]); print(label, [x.decode("utf8", "replace") for x in c])
for mode in ("raw", "render"):
    if mode == "render": s.send(ALT_R, 1.0)
    print("=====", mode); print(pane(s, 23, 36, 60))
    m = find_marker(s, "WRAPSTART", xmin=60)
    cp("drag across soft wrap (row1 col+5 -> row2 col+10):", lambda: drag(s, m[0] + 5, m[1], m[0] + 10, m[1] + 1))
    cp("triple click on wrapped row 2:", lambda: [s.click(m[0] + 8, m[1] + 1, t=.05) for _ in range(3)])
    cp("dbl click on word at wrap:", lambda: s.dbl(m[0] + 20, m[1]))
    cjk = find_marker(s, "中文", xmin=60)
    if cjk:
        cp("drag across CJK (4 cells = 2 glyphs):", lambda: drag(s, cjk[0], cjk[1], cjk[0] + 4, cjk[1]))
        cp("drag mid-glyph (cell 1..3):", lambda: drag(s, cjk[0] + 1, cjk[1], cjk[0] + 3, cjk[1]))
        cp("dbl click CJK:", lambda: s.dbl(cjk[0] + 2, cjk[1]))
s.kill()
