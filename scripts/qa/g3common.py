"""G3 common: exec after g3lib. Fresh data dir, local origin, curl-through-proxy helper."""
import shutil
for d in ("data", "state", "datax"):
    shutil.rmtree(QA + "/" + d, ignore_errors=True)
os.makedirs(QA + "/data", exist_ok=True)
OP = freeport()
ORIGIN = subprocess.Popen([sys.executable, HERE + "/g3_origin.py", str(OP)])
time.sleep(.5)
import atexit; atexit.register(lambda: ORIGIN.kill())


def curl(s, path, method="GET", n=1, extra=()):
    for i in range(n):
        subprocess.run(["curl", "-s", "-o", "/dev/null", "-x", "http://127.0.0.1:%d" % s.port, "-X", method, *extra,
                        "http://127.0.0.1:%d%s" % (OP, path)], timeout=20)
    s.pump(.6)


def done(s=None):
    try:
        if s: s.kill()
    finally:
        ORIGIN.kill()


def ln(s, a=0, b=None, title=""):
    L = s.sc.lines()
    print("--", title, "--")
    for l in L[a:b]:
        if l.strip(): print(l)


def ritual_attack(s, n, from_proxy_row=True):
    """Send selected proxy row to Ritual, mark positions, paste n payload lines, start. Leaves on Ritual tab."""
    s.send(ALT("2"), .5)
    s.send(b"\x1b[B", .3)
    s.send(ALT("i"), .6)
    s.send(ALT("4"), .6)
    s.send(ALT("u"), .5)
    s.send(RIGHT_ALT, .5)
    s.paste("\n".join("p%d" % i for i in range(n)), 1.0)
    s.send(b"\x1b[14~", 1.3)  # F4 start
    s.send(b"\t", .3); s.send(b"\r", 1.0)


def seed(s):
    curl(s, "/a?x=1"); curl(s, "/nf"); curl(s, "/err", "POST"); curl(s, "/redir"); curl(s, "/r", "PUT")
    subprocess.run(["curl", "-s", "-o", "/dev/null", "-x", "http://127.0.0.1:%d" % s.port, "http://localhost:%d/loc" % OP], timeout=20)
    s.pump(.5)
    s.send(ALT("2"), .4); s.send(b"\x1b[B", .3); s.send(b"\x12", .5); s.send(ALT("3"), .5); s.send(b"\x1b[15~", .8)


def rows(s):
    out = []
    for l in s.sc.lines():
        if ("┃" in l or "│" in l) and re.search(r"(Proxy|Recast|Ritual)\s", l) and re.search(r"\d\d:\d\d:\d\d", l): out.append(l.strip("┃ "))
    return out


def title(s):
    for l in s.sc.lines():
        if "━" in l and ("Log" in l[:12] or "HTTP history" in l[:20]) or "▸ Log" in l: return l
    return ""


def filt(s, text, clear=True):
    s.send("/", .3)
    if clear: s.send(b"\x15", .2)
    s.paste(text, .2) if len(text) > 40 else s.send(text, .2)
    s.send("\r", .6)
