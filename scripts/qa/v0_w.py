#!/usr/bin/env python3
import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v0lib.py")).read())
reset()
os.makedirs(CFG); open(CFG + "/config.toml", "w").write('[proxy]\nlisten = "127.0.0.1:18937"\n')
s = S(["--project", "acme"], 30, 150)
for tool in ["Proxy", "Dashboard", "Recast"]:
    s.resize(30, 150)
    s.send({"Proxy": b"\x1b2", "Dashboard": b"\x1b1", "Recast": b"\x1b3"}[tool], .4)
    for c in [90, 100, 110, 120, 130, 140, 150]:
        s.resize(30, c); L = s.text().splitlines()
        where = [n for n, l in (("tab", L[0]), ("status", L[-1])) if "◆" in l]
        print(tool, c, where)
# click at status-bar label when shown
s.send(b"\x1b1", .4); s.resize(30, 100); L = s.text().splitlines()
print(repr(L[-1])); p = s.scr.find("◆")
if p and p[1] == 30:
    s.click(p[0] + 2, p[1], .5); check("status label click", "Open project" in s.text())
s.quit()
