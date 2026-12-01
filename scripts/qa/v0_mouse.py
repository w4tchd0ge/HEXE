#!/usr/bin/env python3
import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v0lib.py")).read())
reset()
os.makedirs(CFG); open(CFG + "/config.toml", "w").write('[proxy]\nlisten = "127.0.0.1:18943"\n')
for n in ("beta", "gamma", "delta"): ptyrun(["--project", n], 1.2)
s = S(["--project", "acme"], 30, 140)
s.send(b"\x10", .3); s.send("recent proj", .3); s.send(b"\r", .5)
p = s.scr.find("gamma"); print("gamma row at", p)
s.wheel(70, p[1], False); s.wheel(70, p[1], True)
s.click(p[0] + 1, p[1], .8)
t = s.text(); check("row click -> switch dialog for gamma", "Switch project" in t and "restarts in gamma" in t, t[-300:])
# click Switch button
b = s.scr.find("[ Switch ]"); s.click(b[0] + 3, b[1], 3.0)
check("Switch click restarts into gamma", "Opened project gamma" in s.text() and "◆ gamma" in s.text(), s.text()[:200])
# disabled row click: open project row
s.send(b"\x10", .3); s.send("open proj", .3); s.send(b"\r", .5)
p = s.scr.find("gamma  /"); s.click(p[0] + 1, p[1], .5); print("click open-now row ->", "Switch project" in s.text(), "Open project" in s.text())
# double click on row quickly
s.send(b"\x1b", .3)
s.send(b"\x10", .3); s.send("open proj", .3); s.send(b"\r", .5)
p = s.scr.find("delta  /"); s.send(b"\x1b[<0;%d;%dM\x1b[<0;%d;%dm\x1b[<0;%d;%dM\x1b[<0;%d;%dm" % ((p[0] + 1, p[1]) * 4), 1.0)
print("double click ->", "Switch project" in s.text(), "alive", s.alive())
# right click / middle click in picker
s.send(b"\x1b", .3); s.send(b"\x1b", .3)
s.send(b"\x10", .3); s.send("open proj", .3); s.send(b"\r", .5)
s.send(b"\x1b[<2;40;8M\x1b[<2;40;8m", .5); s.send(b"\x1b[<1;40;8M\x1b[<1;40;8m", .5)
print("after right/middle click: picker still", "Open project" in s.text())
s.kill()
