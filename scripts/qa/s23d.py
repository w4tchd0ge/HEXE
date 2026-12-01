"""S3: hostile sweep. Every Run row on every service of every host; each Enter outcome recorded, then closed.
The argv log must hold only version probes afterwards. usage: s23d.py [ip ...]"""
import os, re
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "s23lib.py")).read())
s = boot(40, 140)
to_services(s)
import_file(s, Q + "/hostile.xml")
hosts = sys.argv[1:] or ["192.0.2.%d" % i for i in list(range(20, 32)) + [40, 41, 42, 10]]
SV = ["22/tcp", "25/tcp", "80/tcp", "443/tcp", "445/tcp", "3389/tcp"]
def sub_rows(s):
    out = []
    for l in s.sc.lines():
        p = l.split("┃")
        if len(p) >= 5 and "┏" not in l and "┗" not in l:
            r = p[3] if len(p) >= 5 else ""
            out.append(r.strip().lstrip("▸ ").strip())
    return out
def outcome(s):
    t = s.text()
    if "Can't run" in t:
        m = re.search(r"unsafe[^\n┃]*|[^\n┃]*blocked[^\n┃]*|excluded[^\n┃]*", t); return "BLOCKED " + (m.group(0).strip() if m else "?")
    if "This exact command runs" in t:
        cmd = " ".join(l.split("┃")[1].strip() for l in t.split("\n") if "┃" in l and len(l.split("┃")) > 2)
        c = re.search(r"\$ .*?(?:ninteractive|\-p \d+|EHLO|\-tls|--shares|-p \"\"|\"\")?\s+(?:Tab|\[ |Esc)", cmd)
        return "CONFIRM " + re.sub(r"\s+", " ", cmd)[-170:]
    return "OTHER " + t.split("\n")[-1][:80]
nconf = 0
for ip in hosts:
    for si, sv in enumerate(SV):
        pick(s, ip, si)
        open_run(s)
        lab = sub_rows(s)
        for i in range(len(lab)):
            if i:
                open_run(s)
            for _ in range(i): s.send(DOWN, .08)
            s.send(ENTER, .5)
            o = outcome(s)
            print(ip, sv, lab[i][:34].ljust(34), o, flush=True)
            s.send(ESC, .25); s.send(ESC, .2)
        if not lab: print(ip, sv, "(no rows)", flush=True)
        s.send(ESC, .2)
lines = [l for l in argv_log() if "--version" not in l and l not in ("smtp-user-enum\t-h", "ffuf\t-V")]
print("ARGV LOG (non-version):", lines)
