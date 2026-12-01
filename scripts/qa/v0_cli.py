#!/usr/bin/env python3
"""V0 CLI + lock checks. usage: v0_cli.py"""
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "v0lib.py")).read())
reset()
def ls(p): return sorted(os.listdir(p)) if os.path.isdir(p) else None
s = S(["--project", "acme"]); print(s.text()[:0])
check("acme created", os.path.isfile(DATA + "/projects/acme/project.toml"), ls(DATA + "/projects"))
print("acme files:", ls(DATA + "/projects/acme"))
print("modes:", oct(os.stat(DATA + "/projects/acme").st_mode & 0o777), oct(os.stat(DATA + "/projects/acme/project.toml").st_mode & 0o777))
id1 = open(DATA + "/projects/acme/project.toml").read()
rc, o, e = cli("--list-projects"); print("list while open:\n" + o)
check("list shows pid", "pid" in o, o)
# second instance refused
rc, o, e = cli("--project", "acme"); check("second refused", rc != 0 and "pid %d" % s.pid in e, (rc, e))
print("second stderr:", e)
rc, o, e = cli("--project", "acme", "--list-projects"); 
s.quit(); print("exit", s.wait(1))
rc, o, e = cli("--list-projects"); print(o); check("* marker acme", re.search(r"\*\s*acme", o) is not None, o)
s = S(["--project", "acme"]); check("reuse same id", open(DATA + "/projects/acme/project.toml").read() == id1)
# kill -9 then reopen
s.kill(9)
s2 = S(["--project", "acme"]); check("reopen after kill -9", s2.alive() and "open in another" not in s2.text(), s2.text()[-300:]); s2.quit()
# default reopen last
s = S(["--project", "other1"]); s.quit()
s = S([]); rc, o, e = cli("--list-projects"); print(o); s.quit()
check("default reopens last (other1)", re.search(r"\*\s*other1", o) is not None, o)
# path forms
os.makedirs(QA + "/work")
s = S(["--project", QA + "/work/eng"]); check("abs path project", os.path.isfile(QA + "/work/eng/project.toml")); s.quit()
rc, o, e = cli("--project", "./relproj", "--list-projects"); print("rel list", rc, o[-200:], e)
s = S(["--project", "~/x"]); print("tilde:", os.path.isdir(QA + "/home/x"), os.path.isdir(ROOT + "/~"), ls(ROOT)[:0]); s.quit()
# legacy default migrate
shutil.rmtree(DATA + "/projects/default", ignore_errors=True)
os.makedirs(DATA + "/projects/default"); open(DATA + "/projects/default/history.sqlite", "w").close()
s = S(["--project", "default"]); check("legacy migrated", os.path.isfile(DATA + "/projects/default/project.toml"), s.text()[-300:]); print(s.grep("upgraded|created")); s.quit()
# legacy with foreign file refused
os.makedirs(DATA + "/projects/legacy2"); open(DATA + "/projects/legacy2/notes.txt", "w").write("x")
rc, o, e = cli("--project", "legacy2"); print("foreign dir:", rc, e)
check("foreign dir refused", rc != 0 and not os.path.exists(DATA + "/projects/legacy2/project.toml"), e)
# garbage project.toml
os.makedirs(DATA + "/projects/g1"); open(DATA + "/projects/g1/project.toml", "w").write("[package]\nname='x'\n")
rc, o, e = cli("--project", "g1"); print("garbage toml:", rc, e); print(open(DATA + "/projects/g1/project.toml").read())
os.makedirs(DATA + "/projects/g2"); open(DATA + "/projects/g2/project.toml", "wb").write(b"\xff\xfe\x00garbage")
s = S(["--project", "g2"]); print("g2 bad:", ls(DATA + "/projects/g2"), s.grep("bad|set aside")); s.quit()
# bad names
for n in ["..", "../x", "a\x01b", "a‮b", "", "a b", "." , "-x", "x" * 300, "con/..", "a\nb"]:
    try: rc, o, e = cli("--project", n, "--list-projects")
    except Exception as ex: print("name", repr(n), "EXC", ex); continue
    print("name", repr(n)[:30], rc, repr(e)[:120], repr(o[-60:]))
print("tree escape?", ls(DATA + "/projects"), ls(DATA))
