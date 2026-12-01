"""S3: trust persists across restart; a different binary earlier on PATH re-prompts. S23_ID=m"""
import os, re
os.environ.setdefault("S23_ID", "m")
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "s23lib.py")).read())


def rows_now(s):
    rows = []
    for l in s.sc.lines():
        p = l.split("┃")
        if len(p) >= 5 and "┏" not in l and "┗" not in l:
            r = p[3].strip().lstrip("▸ ").strip()
            if r and not r.startswith("──"): rows.append(r)
    return rows


def runrow(s, prefix):
    open_run(s)
    rows = rows_now(s)
    i = [k for k, r in enumerate(rows) if r.startswith(prefix)][0]
    for _ in range(i): s.send(DOWN, .1)
    s.send(ENTER, .8)
    t = s.text()
    return "CONFIRM" if "This exact command runs" in t else "QUEUED/OTHER"


def session(**k):
    s = boot(40, 140, scope=SCOPE42, **k)
    to_services(s)
    if not k.get("keep"): import_file(s, Q + "/hostile.xml")
    pick(s, "192.0.2.42", 2)
    return s


s = session()
print("1st", runrow(s, "ffuf: raft")); s.send(b" ", .3); s.send(ENTER, 1.2)
print("2nd (trusted)", runrow(s, "ffuf: raft")); s.pump(1)
s.kill()
s = session(keep=True)
print("after restart (same PATH)", runrow(s, "ffuf: raft")); s.pump(1)
pt = QA + "/data/projects/default/project.toml"
print(open(pt).read()[-700:] if os.path.exists(pt) else "no project.toml")
s.kill()
s = session(keep=True, altffuf=True)
r = runrow(s, "ffuf: raft")
print("after restart, other ffuf earlier on PATH", r)
sh(s, "alt", (13, 28))
print("argv", [a[:60] for a in real_argv()])
