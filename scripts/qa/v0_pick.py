#!/usr/bin/env python3
import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v0lib.py")).read())
reset()
os.makedirs(CFG); open(CFG + "/config.toml", "w").write('[proxy]\nlisten = "127.0.0.1:18932"\n')
def show(s, a=0, b=40):
    print("\n".join(l for l in s.text().splitlines()[a:b] if l.strip())); print("-" * 60)
# prepare projects
for n in ["acme", "beta", "gamma"]:
    st, t = ptyrun(["--project", n], 1.5)
# a locked one
lk = S(["--project", "locked1"], 30, 100, env={})  # holds lock (proxy port clash is ok)
# non-hexe folder, garbage toml dir, other-user-ish dir
os.makedirs(QA + "/plain"); open(QA + "/plain/a.txt", "w").write("x")
os.makedirs(QA + "/garb"); open(QA + "/garb/project.toml", "w").write("[tool]\nx=1\n")
os.makedirs(QA + "/newer"); open(QA + "/newer/project.toml", "w").write('format="hexe.project"\nschema=9\nid="a"\nname="n"\ncreated="x"\n')
os.makedirs(QA + "/ro"); os.chmod(QA + "/ro", 0o000)

s = S(["--project", "acme"], 40, 150)
# click tab-bar label
p = s.scr.find("◆ acme"); print("label at", p)
s.click(p[0] + 2, p[1]); show(s, 0, 12)
check("tab label opens Open project", "Open project" in s.text())
# wheel + arrows + click row
s.wheel(60, 4, False); s.send(b"\x1b[B", .2); show(s, 2, 10)
s.send(b"\x1b", .3)
# click outside closes
s.click(p[0] + 2, p[1]); s.click(5, 30); check("click outside closes", "Open project" not in s.text())
def pick(path, label):
    s.send(b"\x10", .3); s.send("open proj", .3); s.send(b"\r", .5); s.send(path, .4); s.send(b"\r", 1.0)
    t = s.text(); print("==", label); show(s, 1, 8); show(s, 36, 40)
    s.send(b"\x1b", .3); s.send(b"\x1b", .3)
for path, label in [("locked1", "locked"), (QA + "/plain", "plain dir"), (QA + "/garb", "garbage toml"), (QA + "/newer", "newer"),
                    (QA + "/ro", "unreadable"), (QA + "/nonexist", "missing"), ("acme", "current"), ("a\x07b/..‮", "ctrl chars")]:
    pick(path, label)
s.kill(); lk.kill()
os.chmod(QA + "/ro", 0o700)
