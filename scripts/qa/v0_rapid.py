#!/usr/bin/env python3
import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v0lib.py")).read())
reset()
os.makedirs(CFG); open(CFG + "/config.toml", "w").write('[proxy]\nlisten = "127.0.0.1:18941"\n')
ptyrun(["--project", "beta"], 1.5)
s = S(["--project", "acme"], 30, 140); pid = s.pid
names = ["beta", "acme"]
for i in range(8):
    tgt = names[i % 2]
    s.send(b"\x10", .1); s.send("open proj", .1); s.send(b"\r", .2); s.send(tgt, .2); s.send(b"\r", .3)
    s.send(b"\r", 0.05); s.send(b"\r", 0.05); s.send(b"\r", 2.0)  # confirm + mash
    L = s.text().splitlines()
    print(i, tgt, "alive", s.alive(), "pid same", s.pid == pid, "label:", [x for x in (L[0][-30:],) ], "toast:", s.grep("Opened project")[-1:][0][-40:] if s.grep("Opened project") else None)
# double-send of restart: mash Enter 30x with dialog open
s.send(b"\x10", .1); s.send("open proj", .1); s.send(b"\r", .2); s.send("beta", .2); s.send(b"\r", .3)
s.send(b"\r" * 30, 3.0)
print("after mash alive", s.alive(), s.grep("Opened project")[-1:])
# a second hexe racing with the restart gap
st = s.quit(); print("quit", st)
rc, o, e = cli("--list-projects"); print(o)
ro = QA + "/rodata"; os.makedirs(ro); os.chmod(ro, 0o500)
st, t = ptyrun(["--data-dir", ro, "--config-dir", CFG, "--log-dir", LOG, "--project", "x"], 3, base=False); print("rodata:", st, repr(t[-400:]))
st, t = ptyrun(["--data-dir", ro, "--config-dir", CFG, "--log-dir", LOG], 3, base=False); print("rodata default:", st, repr(t[-400:]))
os.chmod(ro, 0o700)
