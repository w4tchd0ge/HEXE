#!/usr/bin/env python3
import os, json
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v0lib.py")).read())
reset()
os.makedirs(CFG); open(CFG + "/config.toml", "w").write('[proxy]\nlisten = "127.0.0.1:18942"\n')
ptyrun(["--project", "acme"], 1.5)
P = DATA + "/projects"
evil = "ev\x1b]0;PWNED\x07il‮gnp.exe"
os.makedirs(P + "/" + evil);
open(P + "/" + evil + "/project.toml", "w").write('format="hexe.project"\nschema=1\nid="0b5f3c3e-6f0e-4d7a-9d35-2a0c4f7e1b42"\nname="n\\u001b]0;PWN2\\u0007\\u202eame"\ncreated="2026-01-01T00:00:00Z"\n')
rc, o, e = cli("--list-projects"); print(repr(o))
check("list-projects has no raw ESC/BEL/bidi", not re.search("[\x00-\x08\x0b-\x1f\x7f‮]", o), repr(o))
# the same in the pickers
s = S(["--project", "acme"], 30, 140)
s.send(b"\x10", .3); s.send("open proj", .3); s.send(b"\r", .6)
print(s.grep("ev|PWN")); raw = s.raw.decode("utf8", "replace"); check("no OSC in output from picker", "PWN" not in raw.replace("\x1b]0;PWN", "XX") or "\x1b]0;PWN" not in raw, "")
print("raw has ESC ]0;", "\x1b]0;" in raw, "bidi:", "‮" in raw)
s.send(b"\x1b", .2)
# recent-projects.toml with hostile entries
open(DATA + "/recent-projects.toml", "w").write('projects = ["' + "x" * 100000 + '", "/etc", "\\u001b]0;Z\\u0007", "../../../etc"]\n')
s.kill()
s = S(["--project", "acme"], 30, 140); s.send(b"\x10", .3); s.send("recent proj", .3); s.send(b"\r", .6)
print("alive", s.alive()); print("\n".join(l[:140] for l in s.text().splitlines()[:12] if l.strip()))
s.kill()
open(DATA + "/recent-projects.toml", "w").write("\x00\xff garbage")
s = S([], 30, 140); print("garbage recent: alive", s.alive(), s.grep("project|!")[-1:]); s.kill()
