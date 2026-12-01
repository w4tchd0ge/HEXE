#!/usr/bin/env python3
import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v0lib.py")).read())
reset()
os.makedirs(CFG); open(CFG + "/config.toml", "w").write('[proxy]\nlisten = "127.0.0.1:18937"\n')
s = S(["--project", "acme"], 30, 150)
s.send(b"\x1b1", .4)
for c in [90, 95, 100, 105, 110, 135]:
    s.resize(30, c); L = s.text().splitlines()
    print(c, "|" + L[0] + "|"); print(c, "|" + L[-1] + "|")
s.quit()
