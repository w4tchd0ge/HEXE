#!/usr/bin/env python3
import os, shutil
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v0lib.py")).read())
reset()
os.makedirs(CFG); open(CFG + "/config.toml", "w").write('[proxy]\nlisten = "127.0.0.1:18938"\n')
def show(s, a=0, b=40):
    print("\n".join(l[:160] for l in s.text().splitlines()[a:b] if l.strip())); print("-" * 60)
def modes(b): return re.findall(r"\x1b\[\?[0-9;]*[hl]", b.decode("utf8", "replace"))
ptyrun(["--project", "beta"], 1.5)
def open_dialog(s, name):
    s.send(b"\x10", .3); s.send("open proj", .3); s.send(b"\r", .5); s.send(name, .4); s.send(b"\r", 1.0)
# 1. race: lock taken between dialog and confirm
s = S(["--project", "acme"], 30, 120)
open_dialog(s, "beta"); check("dialog open", "Switch project" in s.text())
holder = S(["--project", "beta"], 30, 100)
n = len(s.raw); s.send(b"\r", 3.0)
print("race: alive", s.alive(), "modes", modes(s.raw[n:])); print(repr(s.raw[n:].decode("utf8", "replace")[-700:]))
st = s.wait(2); print("status", st)
holder.kill(); s.kill()
# 2. binary deleted -> exec failure
shutil.copy(BIN, QA + "/hexe_copy")
BIN = QA + "/hexe_copy"
s = S(["--project", "acme"], 30, 120)
open_dialog(s, "beta"); os.remove(BIN)
n = len(s.raw); s.send(b"\r", 3.0)
print("exec fail: alive", s.alive(), "status", s.wait(2)); print(repr(re.sub(r"\x1b\[[0-9;?<>=]*[ -/]*[@-~]", "", s.raw[n:].decode("utf8", "replace"))[-600:]))
print("modes", modes(s.raw[n:]))
s.kill()
