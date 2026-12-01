import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r3lib.py")).read())
open(FX + "/evil2.txt", "wb").write("A\x1b]52;c;SGVsbG8=\x07B\x1b[2JC\u009b31mD‮RTL​ZW\x08\x08 backspace\nline2   sep\r\nline3 ok\n".encode("utf-8"))
s = boot(paths=["/evil2.txt"], rows=40, cols=120)
sel(s, 0); s.send(ALT_R, 1.0)
print(pane(s, 23, 32, 60))
n = len(s.raw); c0 = s.sc.ctl
s.click(80, 27, t=.4); s.send(CTRL_A, .3); s.send(CTRL_C, .5)
c = osc52(s.raw[n:])
print("clip:", c, "| ctl leaked", s.sc.ctl - c0, "| ESC[2J seen in output after render:", s.raw[n:].count(b"\x1b[2J"))
s.kill()
