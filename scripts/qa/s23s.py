"""S3: scope verbs a/e/u over every address; never PTR. S23_ID=s"""
import os, re, string
os.environ.setdefault("S23_ID", "s")
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "s23lib.py")).read())
s = boot(40, 140)
to_services(s)
import_file(s, Q + "/scopes.xml")
sh(s, "import", (1, 22))
SC = QA + "/data/projects/default/scope.toml"


def scope():
    return open(SC).read().split("\n\n", 1)[-1].strip() if os.path.exists(SC) else "(none)"


for flt in ("multi.example", "noaddr", "ptronly", "2001:db8::60", "192.0.2.61"):
    s.send(b"/", .3); s.send(b"\x15", .1); s.send(flt.encode(), .3); s.send(ENTER, .5)
    s.send(b"\x1b[H", .2)
    sh(s, "host row " + flt, (3, 8))
    s.send(b"a", .7)
    t = s.text()
    m = re.findall(r"┃\s+([^┃]+?)\s+┃", t)
    print("dialog:", [x for x in m if x.strip()][:6])
    s.send(ENTER, .6)
    print("toast:", s.sc.lines()[-1][-70:].strip())
    print("scope.toml now:", scope().replace("\n", " | "))
    s.send(b"u", .6)
    print("undo toast:", s.sc.lines()[-1][-70:].strip(), "| scope.toml:", scope().replace("\n", " | "))
    # exclude
    s.send(b"e", .7)
    print("e ->", [x for x in re.findall(r"┃\s+([^┃]+?)\s+┃", s.text()) if x.strip()][:4], "|", s.sc.lines()[-1][-60:].strip())
    s.send(ENTER, .5)
    print("after e scope.toml:", scope().replace("\n", " | "), "|", s.sc.lines()[-1][-60:].strip())
    s.send(b"u", .6)
    print("-----")
