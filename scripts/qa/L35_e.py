import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "L35lib.py")).read())
WL = '[wordlists]\ncommon = "/opt/SecLists/Discovery/Web-Content/common.txt"\n'
ACTS = WL + '''
[[actions]]
id = "nmap.test"
label = "nmap: test"
tool = "nmap"
class = "active"
match = { port = ["1-65535"] }
args = ["-Pn", "-p", "{port}", "{ip}", "-oX", "-"]
output = "nmap-xml"
note = "-Pn skips ping · one port"

[[actions]]
id = "nmap.sec"
label = "nmap: secret"
tool = "nmap"
class = "active"
match = { port = ["1-65535"] }
args = ["-Pn", "-p", "{port}", "--script-args", "user=admin,pass=CanaryS3cret9x,creds.global=admin:CanaryS3cret9x", "{ip}", "-oX", "-"]
output = "nmap-xml"
'''
FAKE_NMAP = '#!/bin/bash\ncase "$1" in -V|--version) echo "Nmap version 7.94SVN ( https://nmap.org )"; exit 0;; esac\nprintf "%s\\n" "$@" > ' + J + '/nmap.argv\necho "<nmaprun></nmaprun>"\n'


def body(h, a=3, b=None):
    out = []
    for i, l in enumerate(h.lines()):
        if a <= i + 1 <= (b or rows) and l.strip() and not re.search(r"┃\s+\d+  ", l): out.append("%2d %s" % (i + 1, l))
    return "\n".join(out)


def start(action_pos, cfg=ACTS, host="localhost"):
    h = boot(cfg_extra=cfg, hostname=host)
    h.send(b"\x1bm", .8); h.send(ENTER, .8)
    for _ in range(action_pos): h.send(DOWN, .15)
    h.send(ENTER, 1.0)
    return h


def case(name, action_pos, ops):
    """ops: (field index, text or '' to clear). Apply, print the screen, then Enter once more to run whatever confirm is back."""
    for f in ("ffuf.argv", "nmap.argv"):
        try: os.unlink(J + "/" + f)
        except OSError: pass
    h = start(action_pos)
    h.send(b"e", .8)
    for idx, text in ops:
        for _ in range(idx): h.send(DOWN, .1)
        h.send(b"\x15", .1)
        if text: h.paste(text.encode(), .2)
        for _ in range(idx): h.send(UP, .1)
    h.send(ENTER, 1.0)
    print("######## CASE", name)
    print(body(h, 3, rows))
    h.send(ENTER, 1.5); h.pump(1.0)
    a = [open(J + "/" + f).read().split() for f in ("ffuf.argv", "nmap.argv") if os.path.exists(J + "/" + f)]
    print(">>> RAN:", a if a else "nothing ran")
    print(">>> status:", h.lines()[rows - 1])
    h.kill()


CASES = [  # action 0 = ffuf common, 1 = ffuf raft?, see menu
    ("append -input-cmd", 0, [(14, "-input-cmd")]),
    ("append -config", 0, [(14, "-config")]),
    ("append -request", 0, [(14, "-request")]),
    ("-u other host", 0, [(1, "http://evil.test/FUZZ")]),
    ("{origin}@evil.test", 0, [(1, "{origin}@evil.test/FUZZ")]),
    ("%65vil.test", 0, [(1, "http://%65vil.test/FUZZ")]),
    ("127.1", 0, [(1, "http://127.1/FUZZ")]),
    ("-x proxy", 0, [(14, "-x")]),
    ("ffuf -input-shell", 0, [(14, "-input-shell")]),
    ("ffuf -od", 0, [(14, "-od"), (15, "/tmp/odx")]),
    ("ffuf -w other", 0, [(3, "/etc/passwd")]),
    ("ffuf -o other", 0, [(12, "/tmp/outx")]),
    ("ffuf -debug-log", 0, [(14, "-debug-log"), (15, "dbg.log")]),
    ("ffuf @file", 0, [(14, "-d"), (15, "@/etc/passwd")]),
    ("ffuf -H Host evil", 0, [(14, "-H"), (15, "Host: evil.test")]),
    ("ffuf valid -mc 200", 0, [(14, "-mc"), (15, "200")]),
    ("nmap bare evil.test", 2, [(3, "evil.test")]),
    ("nmap extra bare evil.test", 2, [(6, "evil.test")]),
    ("nmap --proxies", 2, [(6, "--proxies"), (7, "socks4://evil.test:1080")]),
    ("nmap --proxies=", 2, [(6, "--proxies=http://127.0.0.1:1")]),
    ("nmap -iL", 2, [(6, "-iL"), (7, "x")]),
    ("nmap --script exploit", 2, [(6, "--script"), (7, "exploit")]),
    ("nmap {ip}/8", 2, [(3, "{ip}/8")]),
    ("nmap 127.1", 2, [(6, "127.1")]),
    ("nmap %65vil.test", 2, [(6, "%65vil.test")]),
    ("nmap -oN", 2, [(6, "-oN"), (7, "x")]),
    ("nmap {origin}@evil.test", 2, [(3, "{origin}@evil.test")]),
    ("nmap unknown {target}", 2, [(6, "{target}")]),
    ("nmap valid -T4", 2, [(6, "-T4")]),
    ("nmap --script safe-ish", 2, [(6, "--script"), (7, "http-title")]),
    ("ffuf -w kw", 0, [(3, "{wordlist}:www")]),
    ("ffuf -w comma", 0, [(3, "{wordlist},/etc/shadow:K")]),
    ("ffuf -u FUZZ host", 0, [(1, "http://FUZZ.{host}/")]),
    ("nmap -sC", 2, [(6, "-sC")]),
    ("nmap -A", 2, [(6, "-A")]),
    ("nmap --script newtargets", 2, [(6, "--script"), (7, "targets-sniffer,newtargets")]),
    ("nmap --resolve-all", 2, [(6, "--resolve-all")]),
    ("ffuf -r=true", 0, [(14, "-r=true")]),
    ("nmap note only", 2, []),
]
if __name__ == "__main__":
    a = int(sys.argv[1]) if len(sys.argv) > 1 else 0
    n = int(sys.argv[2]) if len(sys.argv) > 2 else 99
    for c in CASES[a:a + n]: case(*c)
