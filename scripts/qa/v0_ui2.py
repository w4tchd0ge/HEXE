#!/usr/bin/env python3
import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v0lib.py")).read())
reset()
os.makedirs(CFG); open(CFG + "/config.toml", "w").write('[proxy]\nlisten = "127.0.0.1:18936"\n')
def show(s, a=0, b=40):
    print("\n".join(l[:160] for l in s.text().splitlines()[a:b] if l.strip())); print("-" * 60)
ptyrun(["--project", "beta"], 1.5); ptyrun(["--project", "acme"], 1.5)
# Recent with only the open project
s = S(["--project", "acme"], 40, 150)
s.send(b"\x10", .3); s.send("recent proj", .3); s.send(b"\r", .5); show(s, 2, 9)
s.send(b"\x1b", .3)
# New with existing name
s.send(b"\x10", .3); s.send("new proj", .3); s.send(b"\r", .4); s.send("beta", .4); show(s, 2, 8)
s.send(b"\r", .8); show(s, 8, 24)
check("exists -> switch dialog for beta", "Switch project" in s.text())
# click Cancel
p = s.scr.find("[ Cancel ]"); print("cancel at", p)
s.click(p[0] + 3, p[1], .5); check("click Cancel closes", "Switch project" not in s.text())
# filter nonmatch in Recent/Open
s.send(b"\x10", .3); s.send("open proj", .3); s.send(b"\r", .4); s.send("zzzz", .3); show(s, 2, 8)
s.send(b"\x1b", .3)
# palette discoverability: switch
s.send(b"\x10", .3); s.send("switch", .4); show(s, 2, 7); s.send(b"\x1b", .3)
# help header
s.send(b"?", .5); show(s, 0, 6); s.send(b"\x1b", .3)
# narrower sizes
for (r, c) in [(30, 100), (24, 80), (16, 60), (10, 40), (8, 20)]:
    s.resize(r, c); print("SIZE", r, c); show(s, 0, 3); show(s, r - 2, r)
    s.send(b"?", .5); print(" help:", [l[:c] for l in s.text().splitlines() if "Project" in l][:2]); s.send(b"\x1b", .3)
s.resize(30, 100)
p = s.scr.find("◆ acme"); print("statusbar label at", p)
if p: s.click(p[0] + 2, p[1], .5); check("status label click opens Open project", "Open project" in s.text()); s.send(b"\x1b", .3)
# picker at small sizes
for (r, c) in [(16, 60), (10, 40), (8, 20)]:
    s.resize(r, c); s.send(b"\x10", .3); s.send("open proj", .3); s.send(b"\r", .5); print("PICKER", r, c); show(s, 0, r); s.send(b"\x1b", .3); s.send(b"\x1b", .3)
s.resize(40, 150)
# rapid: open picker, type, enter 30 times
for i in range(20):
    s.send(b"\x10open proj\r\x1b\x1b", .02)
s.pump(1); show(s, 0, 3)
check("still alive after rapid", s.alive())
# garbage paste
s.send(b"\x10", .2); s.send("open proj", .2); s.send(b"\r", .4)
s.send(b"\x1b[200~" + (b"A" * 100000) + b"\x1b[201~", 1.5); show(s, 2, 6)
s.send(b"\r", 1.5); show(s, 2, 6)
s.send(b"\x1b", .3); s.send(b"\x1b", .3)
print("alive", s.alive()); s.quit()
