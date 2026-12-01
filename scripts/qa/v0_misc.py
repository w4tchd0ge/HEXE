#!/usr/bin/env python3
import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v0lib.py")).read())
reset()
os.makedirs(CFG); open(CFG + "/config.toml", "w").write('[proxy]\nlisten = "127.0.0.1:18939"\n')
def modes(b): return re.findall(r"\x1b\[\?[0-9;]*[hl]", b.decode("utf8", "replace"))
s = S(["--project", "acme"], 30, 100)
r = s.raw.decode("utf8", "replace")
print("title seq:", re.findall(r"\x1b\]2;[^\x07\x1b]*(?:\x07|\x1b\\)", r), "push/pop:", re.findall(r"\x1b\[2[23];[0-2]t", r))
s.quit(); r = s.raw.decode("utf8", "replace"); print("after quit seqs:", re.findall(r"\x1b\[2[23];[0-2]t", r), re.findall(r"\x1b\]2;[^\x07\x1b]*(?:\x07|\x1b\\)", r))
# hostile project name in path -> title
hn = QA + "/we‮ird\x07name"
try:
    os.makedirs(hn)
    s = S(["--project", hn], 30, 100)
    r = s.raw.decode("utf8", "replace"); print("hostile title:", [t for t in re.findall(r"\x1b\]2;[^\x07\x1b]*(?:\x07|\x1b\\)", r)], "bidi in raw:", "‮" in r)
    s.kill()
except Exception as e: print("hostile dir EXC", e)
# panic restore
s = S(["--project", "acme"], 30, 100, env={"HEXE_TEST_PANIC": "1"}); st = s.wait(4)
print("panic: status", st, "modes tail", modes(s.raw)[-8:])
termios_ok = termios.tcgetattr(s.fd)[3]
print("canon/echo", bool(termios_ok & termios.ICANON), bool(termios_ok & termios.ECHO))
s2 = S(["--project", "acme"], 30, 100); check("lock released after panic", s2.alive() and "another hexe" not in s2.text()); s2.kill()
# SIGTERM while dialog open
s = S(["--project", "acme"], 30, 100); s.kill(15); print("sigterm ok", s.dead)
# set_title = false
open(CFG + "/config.toml", "a").write('[ui]\nset_title = false\n')
s = S(["--project", "acme"], 30, 100); print("set_title=false seqs:", re.findall(r"\x1b\]2;[^\x07\x1b]*", s.raw.decode("utf8", "replace"))); s.kill()
