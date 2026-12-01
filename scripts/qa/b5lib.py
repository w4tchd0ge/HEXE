#!/usr/bin/env python3
"""B5 WebSockets QA helpers: hexe in a pty with an attribute-tracking VT emulator.
All state under target/qa/h3 (HOME, TMPDIR, data/config/log). Import via exec()."""
import os, re, sys, pty, time, select, fcntl, termios, struct, signal, unicodedata, subprocess, socket
ROOT = os.path.abspath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", ".."))
BIN = os.environ.get("HEXE_BIN") or os.path.join(ROOT, "target", "debug", "hexe")
QA = os.path.join(ROOT, "target", "qa", "b5")
HERE = os.path.dirname(os.path.abspath(__file__))
for d in ("home", "tmp", "cfg", "data", "log"):
    os.makedirs(QA + "/" + d, exist_ok=True)


def check(name, ok, info=""):
    print(("PASS " if ok else "FAIL ") + name + ((" :: " + str(info)) if (info and not ok) or os.environ.get("V") else ""), flush=True)


class Cell:
    __slots__ = ("ch", "fg", "bg", "at")

    def __init__(s, ch=" ", fg=None, bg=None, at=()):
        s.ch, s.fg, s.bg, s.at = ch, fg, bg, at


class Screen:
    def __init__(s, rows, cols):
        s.buf = b""; s.pending = ""; s.ctl = 0; s.resize(rows, cols)

    def resize(s, rows, cols):
        s.rows, s.cols = rows, cols
        s.g = [[Cell() for _ in range(cols)] for _ in range(rows)]; s.r = s.c = 0
        s.fg = s.bg = None; s.at = set()

    def feed(s, data):
        if not hasattr(s, "dec"):
            import codecs; s.dec = codecs.getincrementaldecoder("utf8")("replace")
        t = s.pending + s.dec.decode(data); s.pending = ""; s.buf = b""; i = 0; n = len(t)
        while i < n:
            ch = t[i]
            if ch == "\x1b":
                m = re.compile(r"\x1b\[([0-9;:?<>=]*)([ -/]*)([@-~])").match(t, i)
                if m:
                    s.csi(m.group(1), m.group(3)); i = m.end(); continue
                if i + 1 < n and t[i + 1] in "]P_^":
                    e = t.find("\x07", i); e2 = t.find("\x1b\\", i)
                    ends = [x for x in (e, e2) if x >= 0]
                    if not ends:
                        s.pending = t[i:]; break
                    s.osc = t[i:min(ends)]; i = min(ends) + 1; continue
                if i + 1 >= n or t[i + 1] == "[":
                    s.pending = t[i:]; break
                i += 2; continue
            if ch == "\r": s.c = 0
            elif ch == "\n": s.r = min(s.r + 1, s.rows - 1)
            elif ch >= " " and ch != "\x7f":
                w = 0 if unicodedata.combining(ch) else (2 if unicodedata.east_asian_width(ch) in "WF" else 1)
                if w and s.r < s.rows and s.c < s.cols:
                    s.g[s.r][s.c] = Cell(ch, s.fg, s.bg, frozenset(s.at))
                    if w == 2 and s.c + 1 < s.cols: s.g[s.r][s.c + 1] = Cell("", s.fg, s.bg, frozenset(s.at))
                    s.c += w
            elif ch < " " and ch not in "\r\n\x07\x08\t":
                s.ctl += 1  # raw control char reached the terminal
            i += 1

    def sgr(s, p):
        a = p.replace(":", ";").split(";") if p else ["0"]
        a = [int(x) if x else 0 for x in a]; k = 0
        names = {1: "bold", 2: "dim", 3: "italic", 4: "ul", 7: "rev", 9: "strike"}
        while k < len(a):
            v = a[k]
            if v == 0: s.fg = s.bg = None; s.at = set()
            elif v in names: s.at.add(names[v])
            elif v == 22: s.at -= {"bold", "dim"}
            elif v == 24: s.at.discard("ul")
            elif v == 27: s.at.discard("rev")
            elif 30 <= v <= 37 or 90 <= v <= 97: s.fg = ("c", v)
            elif 40 <= v <= 47 or 100 <= v <= 107: s.bg = ("c", v)
            elif v == 39: s.fg = None
            elif v == 49: s.bg = None
            elif v in (38, 48):
                tgt = "fg" if v == 38 else "bg"
                if k + 1 < len(a) and a[k + 1] == 5: setattr(s, tgt, ("i", a[k + 2])); k += 2
                elif k + 1 < len(a) and a[k + 1] == 2: setattr(s, tgt, ("rgb", a[k + 2], a[k + 3], a[k + 4])); k += 4
            k += 1

    def csi(s, p, f):
        if f == "m": return s.sgr(p)
        a = [int(x) if x.isdigit() else 0 for x in re.split(r"[;]", p.lstrip("?<>="))] if p else []
        g = lambda k, d=1: (a[k] if len(a) > k and a[k] else d)
        if f in "Hf": s.r = min(g(0) - 1, s.rows - 1); s.c = min(g(1) - 1, s.cols - 1)
        elif f == "A": s.r = max(0, s.r - g(0))
        elif f == "B": s.r = min(s.rows - 1, s.r + g(0))
        elif f == "C": s.c = min(s.cols - 1, s.c + g(0))
        elif f == "D": s.c = max(0, s.c - g(0))
        elif f == "G": s.c = min(g(0) - 1, s.cols - 1)
        elif f == "d": s.r = min(g(0) - 1, s.rows - 1)
        elif f == "K":
            m = a[0] if a else 0
            rng = range(s.c, s.cols) if m == 0 else range(0, s.c + 1) if m == 1 else range(s.cols)
            for x in rng: s.g[s.r][x] = Cell()
        elif f == "J":
            m = a[0] if a else 0
            if m in (2, 3): s.g = [[Cell() for _ in range(s.cols)] for _ in range(s.rows)]
        elif f == "X":
            for x in range(s.c, min(s.cols, s.c + g(0))): s.g[s.r][x] = Cell()

    def lines(s): return ["".join(c.ch for c in r).rstrip() for r in s.g]
    def text(s): return "\n".join(s.lines())


def freeport():
    k = socket.socket(); k.bind(("127.0.0.1", 0)); p = k.getsockname()[1]; k.close(); return p


class S:
    def __init__(s, rows=40, cols=120, term="xterm-256color", extra=(), env=None, colorterm=None, cfg=None):
        e = dict(os.environ, HOME=QA + "/home", TMPDIR=QA + "/tmp", XDG_STATE_HOME=QA + "/state",
                 XDG_CONFIG_HOME=QA + "/cfgx", XDG_DATA_HOME=QA + "/datax", TERM=term)
        for k in ("COLORTERM", "NO_COLOR", "TERM_PROGRAM"): e.pop(k, None)
        if colorterm: e["COLORTERM"] = colorterm
        e.update(env or {})
        s.port = freeport()
        open(QA + "/cfg/config.toml", "w").write(cfg or '[proxy]\nlisten = "127.0.0.1:%d"\nupstream_tls_verify = false\n' % s.port)
        args = ["--data-dir", QA + "/data", "--config-dir", QA + "/cfg", "--log-dir", QA + "/log", *extra]
        s.sc = Screen(rows, cols); s.raw = b""; s.dead = False
        s.pid, s.fd = pty.fork()
        if s.pid == 0: os.execve(BIN, [BIN] + args, e)
        s.size(rows, cols); s.pump(1.0); s.kbd(); s.pump(.8)

    def kbd(s):
        if b"\x1b[?u" in s.raw: os.write(s.fd, b"\x1b[?0u\x1b[?62c")

    def size(s, r, c):
        fcntl.ioctl(s.fd, termios.TIOCSWINSZ, struct.pack("HHHH", r, c, 0, 0)); s.sc.resize(r, c)
        try: os.kill(s.pid, signal.SIGWINCH)
        except ProcessLookupError: pass

    def pump(s, t=.3):
        end = time.time() + t
        while time.time() < end:
            if select.select([s.fd], [], [], 0.05)[0]:
                try: d = os.read(s.fd, 1 << 20)
                except OSError: break
                if not d: break
                s.raw += d; s.sc.feed(d)
        return s.sc.text()

    def send(s, d, t=.3):
        if isinstance(d, str): d = d.encode()
        os.write(s.fd, d); return s.pump(t)

    def click(s, x, y, b=0, t=.3):
        os.write(s.fd, b"\x1b[<%d;%d;%dM" % (b, x, y)); s.pump(.05)
        return s.send(b"\x1b[<%d;%d;%dm" % (b, x, y), t)

    def dbl(s, x, y, t=.4):
        for _ in range(2):
            os.write(s.fd, b"\x1b[<0;%d;%dM" % (x, y)); s.pump(.03)
            os.write(s.fd, b"\x1b[<0;%d;%dm" % (x, y)); s.pump(.03)
        return s.pump(t)

    def wheel(s, x, y, up=True, n=1):
        for _ in range(n):
            os.write(s.fd, b"\x1b[<%d;%d;%dM" % (64 if up else 65, x, y)); s.pump(.03)
        return s.pump(.3)

    def paste(s, data, t=.5):
        if isinstance(data, str): data = data.encode()
        os.write(s.fd, b"\x1b[200~" + data + b"\x1b[201~"); return s.pump(t)

    def text(s): return s.sc.text()
    def has(s, *n): t = s.text(); return all(x in t for x in n)

    def find(s, pat):
        out = []
        for y, l in enumerate(s.sc.lines()):
            for m in re.finditer(pat, l): out.append((m.start() + 1, y + 1))
        return out

    def cellat(s, x, y): return s.sc.g[y - 1][x - 1]

    def alive(s):
        if s.dead: return False
        try: p, st = os.waitpid(s.pid, os.WNOHANG)
        except ChildProcessError: s.dead = True; return False
        if p: s.dead = True; s.status = st
        return not p

    def rss(s):
        try:
            for l in open("/proc/%d/status" % s.pid):
                if l.startswith("VmRSS"): return int(l.split()[1]) // 1024
        except OSError: return -1

    def kill(s):
        try: os.kill(s.pid, signal.SIGKILL); os.waitpid(s.pid, 0)
        except Exception: pass
        s.dead = True

    def show(s, title=""): print("=" * 8, title, "=" * 8); print(s.text())


ALT = lambda k: b"\x1b" + k.encode()
RIGHT_ALT = b"\x1b[1;3C"; LEFT_ALT = b"\x1b[1;3D"


import atexit, shutil as _sh
_procs = []
def _cleanup():
    for p in _procs:
        try: p.kill()
        except Exception: pass
    for sess in list(_sessions):
        sess.kill()
_sessions = []
atexit.register(_cleanup)
_oinit = S.__init__
def _ninit(self, *a, **k): _oinit(self, *a, **k); _sessions.append(self)
S.__init__ = _ninit

def origin(port=None):
    port = port or freeport()
    p = subprocess.Popen([sys.executable, HERE + "/b5_origin.py", str(port), QA + "/o.crt", QA + "/o.key"], stdout=subprocess.PIPE)
    p.stdout.readline(); _procs.append(p); return port

def cli(s, sc, url, *x, t=15, wait=True):
    p = subprocess.Popen([sys.executable, HERE + "/b5cli.py", sc, str(s.port), url, QA + "/data/ca/hexe-ca-cert.pem", *x], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    _procs.append(p)
    if not wait: return p
    end = time.time() + t
    while p.poll() is None and time.time() < end: s.pump(.2)
    if p.poll() is None: p.kill(); print("CLIENT TIMEOUT")
    return p.stdout.read()
