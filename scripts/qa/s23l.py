"""S3: wordlist change / intrusive dialog detail. run with S23_ID=l"""
import os, re
os.environ.setdefault("S23_ID", "l")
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


def runrow(prefix, show=False):
    open_run(s)
    rows = rows_now()
    i = [k for k, r in enumerate(rows) if r.startswith(prefix)][0]
    for _ in range(i): s.send(DOWN, .1)
    s.send(ENTER, .8)
    if show: sh(s, prefix, (10, 34))


runrow("ffuf: spray", True)
s.send(ESC, .4)
runrow("ffuf: common", True)
s.send(b" ", .3); s.send(ENTER, 1.2)
print("argv", len(real_argv()))
runrow("ffuf: common")
s.pump(1)
print("argv (2 if trusted)", len(real_argv()))
open(WL + "/common2.txt", "w").write("x\n")
wcfg(s, ('[wordlists]\ncommon = "%s/common2.txt"\nraft-small-directories = "%s/raft.txt"\nsmtp-users = "%s/users.txt"\n' % (WL, WL, WL)) + ACT)
s.pump(3)
runrow("ffuf: common", True)
s.send(ESC, .3); s.send(ESC, .3)
print("argv", real_argv()[-1][-150:])
