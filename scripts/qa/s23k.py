"""S3: don't-ask-again, intrusive, disabled rows. run with S23_ID=k"""
import os, re
os.environ.setdefault("S23_ID", "k")
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "s23lib.py")).read())
ACT = '''
[[actions]]
id = "web.spray"
label = "ffuf: spray"
tool = "ffuf"
class = "intrusive"
match = { service = ["http*"] }
args = ["-u", "{scheme}://{host}:{port}/", "-w", "{wordlist}"]
wordlist = "common"

[[actions]]
id = "web.whatweb"
label = "whatweb: fingerprint"
tool = "whatweb"
class = "passive"
match = { service = ["http*"] }
args = ["{scheme}://{host}:{port}/"]
'''
s = boot(40, 140, scope=SCOPE42, extra_cfg=ACT)
to_services(s)
import_file(s, Q + "/hostile.xml")
pick(s, "192.0.2.42", 2)


def rows_now():
    rows = []
    for l in s.sc.lines():
        p = l.split("┃")
        if len(p) >= 5 and "┏" not in l and "┗" not in l:
            r = p[3].strip().lstrip("▸ ").strip()
            if r and not r.startswith("──"): rows.append(r)
    return rows


open_run(s)
sh(s, "run menu", (9, 20))
ROWS = rows_now()
print("ROWS", ROWS)
s.send(ESC, .3); s.send(ESC, .3)


def runrow(label_prefix):
    open_run(s)
    rows = rows_now()
    i = [k for k, r in enumerate(rows) if r.startswith(label_prefix)][0]
    for _ in range(i): s.send(DOWN, .1)
    s.send(ENTER, .8)
    t = s.text()
    st = "CONFIRM" if "This exact command runs" in t else ("BLOCKED/INFO" if ("Can't run" in t or "nstall" in t) else "QUEUED/OTHER")
    print(label_prefix, "->", st, "| box" if "Don't ask again" in t else "| nobox", "|", s.sc.lines()[-1][-45:].strip(), flush=True)
    return t


runrow("whatweb")
s.send(ESC, .4); s.send(ESC, .3)
runrow("ffuf: raft")
s.send(b" ", .3); s.send(ENTER, 1.2)
runrow("ffuf: raft")
s.pump(1); print("argv n (expect 2: trusted second run)", len(real_argv()))
os.unlink(s.bd + "/ffuf"); os.makedirs(QA + "/alt", exist_ok=True)
import shutil; shutil.copy(Q + "/bin/ffuf", QA + "/alt/ffuf"); os.symlink(QA + "/alt/ffuf", s.bd + "/ffuf")
s.pump(1)
runrow("ffuf: raft")
sh(s, "after binary repoint", (13, 28))
s.send(ESC, .3)
print("argv n", len(real_argv()))
