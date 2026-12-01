"""K6 harness helpers (exec'd): mock interactsh + k6 origin + hexe in a pty. Loopback only.
Set QA_ROOT to a dir under target/ (HOME and TMPDIR are pointed there)."""
import sys, os, re, time, json, tempfile, subprocess
_a = sys.argv; HERE1 = os.path.dirname(os.path.abspath(__file__))
QA_ROOT = os.environ.get("QA_ROOT") or os.path.abspath(os.path.join(HERE1, "..", "..", "target", "qa"))
os.makedirs(QA_ROOT, exist_ok=True)
os.environ["HOME"] = QA_ROOT; os.environ["TMPDIR"] = QA_ROOT; tempfile.tempdir = QA_ROOT
os.environ["XDG_CONFIG_HOME"] = QA_ROOT + "/xc"; os.environ["XDG_DATA_HOME"] = QA_ROOT + "/xd"
exec(open(os.path.join(HERE1, "k5lib.py")).read()); sys.argv = _a
F4 = b"\x1b[14~"; ALT_P = b"\x1bp"; ALT_K = b"\x1bk"

class KK(K):
    def __init__(s, mod=2, delay=0, backend=True, extra="", only=None, **kw):
        K.__init__(s, extra=extra, **kw)
        s.pport = int(re.search(r'listen = "127.0.0.1:(\d+)"', s.cfg).group(1))
        s.oport = freeport(); s.olog = s.d + "/origin.log"; open(s.olog, "w").close()
        env = dict(os.environ, ORIGIN_LOG=s.olog)
        p = subprocess.Popen([sys.executable, "-I", HERE1 + "/k6_origin.py", str(s.oport), str(s.mport), str(mod), str(delay)] + ([only] if only else []), env=env)
        s.procs.append(p); time.sleep(.5)
    def nreq(s): return len([l for l in open(s.olog, errors="replace") if l.startswith("===")])
    def reqs(s): return [l.strip() for l in open(s.olog, errors="replace") if l.startswith("===")]
    def curl(s, path="/x", *a):
        return subprocess.run(["curl", "-s", "-m", "10", "-x", "http://127.0.0.1:%d" % s.pport, *a, "http://127.0.0.1:%d%s" % (s.oport, path)], capture_output=True)

def pump_for(s, t):
    s.pump(t)
def scr(s): return s.scr.text()
def show(s, tag=""):
    print("----- %s -----" % tag)
    print("\n".join(l.rstrip() for l in scr(s).splitlines()))
    print("-----", flush=True)
def waitfor(s, pat, t=8):
    end = time.time() + t
    while time.time() < end:
        if re.search(pat, scr(s)): return True
        s.pump(.2)
    return bool(re.search(pat, scr(s)))
def consent_on(s):
    """Accept the privacy dialog (Tab to Turn on, Enter) after the 1 s grace."""
    waitfor(s, "Turn on Oracle", 5); s.pump(1.3)
    p = s.scr.find("[ Turn on ]")
    if p: s.send(clk(p[0] + 3, p[1]), 1.5)
    return p is not None
def to_ritual(k, s, path="/echo?q=abc"):
    """Proxy a request, select first history row, Alt+I -> Ritual tab, Alt+4."""
    p = k.curl(path, "-H", "Cookie: sid=abc123", "-d", "user=al&pass=pw")
    s.pump(.8); s.send(clk(20, 6), .4); s.send(b"\x1bi", .8); s.send(b"\x1b4", .8)
def one_pos(s):
    x, y = s.scr.find("abc HTTP"); s.send(clk(x + 1, y), .15); s.send(clk(x + 1, y), .3); s.send(b"\x1ba", .4)
def two_pos(s):
    one_pos(s)
    x, y = s.scr.find("sid=abc123"); s.send(clk(x + 6, y), .15); s.send(clk(x + 6, y), .3); s.send(b"\x1ba", .4)
RIGHT = b"\x1b[C"; LEFT = b"\x1b[D"; DOWN = b"\x1b[B"; UP = b"\x1b[A"
def payloads_view(s):
    if "Payload set" in scr(s): return
    for _ in range(4):
        if "Payload set" in scr(s): return
        s.send(b"\x1b[1;3C" if re.search(r"Positions ·", scr(s)) else b"\x1b[1;3D", .5)
def scr_find_line(s, pat):
    for i, l in enumerate(scr(s).splitlines()):
        if re.search(pat, l): return i + 1, l
    return None, None
def anydlg(s):
    t = scr(s); return "Attack a host out of scope" in t or ("Replace " in t and "results?" in t)
def go(s, wait=30, expect_done=True):
    s.send(F4, .02)
    for _ in range(2):
        end = time.time() + 2
        while time.time() < end and not anydlg(s): s.pump(.02)
        if not anydlg(s): break
        s.pump(1.4); s.send(b"\t", .2); s.send(b"\r", .4)
    if not expect_done: return
    end = time.time() + wait
    while time.time() < end:
        l = scr(s).splitlines()
        if len(l) > 2 and re.search(r"finished|cancelled|failed", l[2]): break
        s.pump(.2)
    s.pump(.5)
def set_type_oracle(s, count=None, custom=False):
    payloads_view(s); s.send(DOWN, .2)
    for i in range(6): s.send(RIGHT, .15)
    if count is not None:
        s.send(DOWN, .2); s.send(b"\r", .2); s.send(b"\x01", .1); s.send(str(count).encode(), .1); s.send(b"\r", .3)
        s.send(UP, .2)
    if custom:
        s.send(DOWN, .2); s.send(DOWN, .2); s.send(RIGHT, .3); s.send(UP, .1); s.send(UP, .1)
def results_view(s): s.send(b"\x1b[1;3C", .5); s.send(b"\x1b[1;3C", .5)
