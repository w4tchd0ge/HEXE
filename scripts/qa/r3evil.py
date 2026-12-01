import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r3lib.py")).read())
open(FX + "/evil.txt", "wb").write(b"A\x1b]52;c;SGVsbG8=\x07B\x1b[2JC\xc2\x9b31mD\xe2\x80\xaeRTL\xe2\x80\x8bZW\x00NUL\xff\xfe badutf8 END-EVIL\nline2 \x08\x08\x08 backspace\r\nline3\n")
open(FX + "/u16.txt", "wb").write("﻿hello utf16 MARKER é中\nsecond line\n".encode("utf-16"))
s = boot(paths=["/evil.txt", "/u16.txt"], rows=40, cols=120)
def run(label):
    n = len(s.raw); c0 = s.sc.ctl
    s.click(80, 27, t=.4); s.send(CTRL_A, .3); s.send(CTRL_C, .5)
    c = osc52(s.raw[n:])
    print(label, "| clip:", c, "| raw ESC/BEL in clip:", [bool(re.search(rb"[\x00-\x08\x0b-\x1f\x7f]", x)) for x in c], "| ctl leaked to terminal:", s.sc.ctl - c0)
    print(pane(s, 23, 30, 60))
sel(s, 0); s.pump(.6); run("raw view")
s.send(ALT_R, 1.0); run("render view")
sel(s, 1); s.pump(1.0); run("render utf16")
s.send(ALT_R, 1.0); run("raw utf16")
s.kill()
