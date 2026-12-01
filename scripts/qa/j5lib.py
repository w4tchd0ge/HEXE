#!/usr/bin/env python3
"""J5 (Settings) + S5 (Services actions) QA helpers. Import via exec().
State under target/qa/j5 (HOME, config, data, a scratch bin/ holding ONLY fake
ffuf / sslscan). PATH is that bin/ and nothing else: the real ffuf/nmap are
never reachable. Only 127.0.0.1 is ever contacted."""
import os, re, sys, pty, time, select, fcntl, termios, struct, signal, subprocess, socket, shutil, threading, http.server
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "b5lib.py")).read())
ROOT = os.path.abspath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", ".."))
BIN = os.environ.get("HEXE_BIN") or os.path.join(ROOT, "target", "debug", "hexe")
J = os.path.join(ROOT, "target", "qa", "j5")
FAKE_FFUF = r'''#!/bin/sh
out=""
url=""
while [ $# -gt 0 ]; do
  case "$1" in
    -o) out="$2"; shift 2 ;;
    -u) url="$2"; shift 2 ;;
    *) shift ;;
  esac
done
base="${url%FUZZ}"
echo "fake ffuf: $url"
printf '{"commandline":"fake","results":[{"url":"%sadmin","status":301,"length":169,"words":5,"lines":8,"content-type":"text/html","redirectlocation":"%sadmin/","input":{"FUZZ":"admin"}},{"url":"%srobots.txt","status":200,"length":42},{"url":"http://evil.example/x","status":200},{"url":"%sa b","status":200}]}' "$base" "$base" "$base" "$base" > "$out"
'''
FAKE_SSLSCAN = r'''#!/bin/sh
for a; do t="$a"; done
host="${t%:*}"
port="${t##*:}"
printf 'Version: fake\n<?xml version="1.0" encoding="UTF-8"?>\n<document title="SSLScan Results" version="2.0.0-fake"><ssltest host="%s" sniname="%s" port="%s"><protocol type="tls" version="1.0" enabled="1"/><protocol type="tls" version="1.2" enabled="1"/><cipher status="accepted" sslversion="TLSv1.0" bits="112" cipher="DES-CBC3-SHA" strength="medium"/><certificates><certificate type="short"><signature-algorithm>sha256WithRSAEncryption</signature-algorithm><pk error="false" type="RSA" bits="1024"/><subject><![CDATA[www.example]]></subject><self-signed>true</self-signed><expired>false</expired></certificate></certificates></ssltest></document>\n' "$host" "$host" "$port"
'''


def fresh(fakes=True):
    """Wipe state; recreate dirs and the fake-only bin/."""
    shutil.rmtree(J, ignore_errors=True)
    for d in ("home", "tmp", "cfg", "data", "log", "bin", "state", "cfgx", "datax"):
        os.makedirs(J + "/" + d)
    if fakes:
        for n, b in (("ffuf", FAKE_FFUF), ("sslscan", FAKE_SSLSCAN)):
            p = J + "/bin/" + n
            open(p, "w").write(b); os.chmod(p, 0o755)
    r = subprocess.run(["/bin/sh", "-c", "command -v ffuf nmap sslscan"], env={"PATH": J + "/bin"}, capture_output=True, text=True)
    for l in r.stdout.split():
        assert l.startswith(J + "/bin/"), "real tool reachable: " + l


def cfgpath(): return J + "/cfg/config.toml"


def write_cfg(txt, mode=None):
    open(cfgpath(), "wb").write(txt if isinstance(txt, bytes) else txt.encode())
    if mode: os.chmod(cfgpath(), mode)


def base_cfg(port, extra=""):
    return '[proxy]\nlisten = "127.0.0.1:%d"\n%s' % (port, extra)


class H:
    def __init__(s, rows=24, cols=80, extra=(), env=None):
        e = dict(os.environ, HOME=J + "/home", TMPDIR=J + "/tmp", XDG_STATE_HOME=J + "/state",
                 XDG_CONFIG_HOME=J + "/cfgx", XDG_DATA_HOME=J + "/datax", TERM="xterm-256color", PATH=J + "/bin")
        for k in ("COLORTERM", "NO_COLOR", "TERM_PROGRAM", "EDITOR", "TMUX"): e.pop(k, None)
        e.update(env or {})
        args = ["--data-dir", J + "/data", "--config-dir", J + "/cfg", "--log-dir", J + "/log", *extra]
        s.sc = Screen(rows, cols); s.raw = b""; s.dead = False
        s.pid, s.fd = pty.fork()
        if s.pid == 0: os.execve(BIN, [BIN] + args, e)
        s.size(rows, cols); s.pump(1.0); s.kbd(); s.pump(.8)

    def wr(s, d):
        """Write all of d (a pty takes ~4 KiB at a time), draining output meanwhile."""
        mv = memoryview(d)
        while len(mv):
            try: n = os.write(s.fd, mv[:4096]); mv = mv[n:]
            except BlockingIOError: pass
            s.pump(.01)

    def send(s, d, t=.3):
        if isinstance(d, str): d = d.encode()
        s.wr(d); return s.pump(t)

    def paste(s, data, t=.5):
        if isinstance(data, str): data = data.encode()
        s.wr(b"\x1b[200~" + data + b"\x1b[201~"); return s.pump(t)

    kbd = S.kbd; size = S.size; pump = S.pump; click = S.click; dbl = S.dbl
    wheel = S.wheel; text = S.text; has = S.has; find = S.find; cellat = S.cellat
    rss = S.rss; alive = S.alive; kill = S.kill; show = S.show;

    def lines(s): return s.sc.lines()

    def goto(s, name):
        s.send(b"\x10", .2); s.wait("Command palette", 5); s.send(name.encode(), .3)
        s.wait("Navigation: " + re.escape(name), 5); s.send(b"\r", .3)
        s.wait("Sections|Dashboard", 5); s.pump(.3)

    def clickt(s, pat, nth=0, dx=1, b=0, t=.5, ymin=1):
        out = [p for p in s.find(pat) if p[1] >= ymin]
        if len(out) <= nth: return False
        x, y = out[nth]; s.click(x + dx, y, b, t); return True

    def dclickt(s, pat, dx=1):
        o = s.find(pat)
        if not o: return False
        s.dbl(o[0][0] + dx, o[0][1]); return True

    def wait(s, pat, t=6.0, absent=False):
        """Pump until regex pat is on screen (or gone); True on success."""
        end = time.time() + t
        while time.time() < end:
            s.pump(.15)
            if bool(re.search(pat, s.text())) != absent: return True
        return False

    def quit(s):
        s.send(b"\x11", .5); s.send(b"\r", 1.2)


def toml_of(): return open(cfgpath(), "rb").read()


HITS = []


def serve(port, body=b"ok"):
    class Hd(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            HITS.append((self.path, dict(self.headers)))
            self.send_response(200); self.send_header("Content-Length", str(len(body))); self.end_headers(); self.wfile.write(body)
        def log_message(self, *a): pass
    srv = http.server.ThreadingHTTPServer(("127.0.0.1", port), Hd)
    threading.Thread(target=srv.serve_forever, daemon=True).start(); return srv


import atexit
_hs = []
_oi = H.__init__
def _ni(self, *a, **k): _oi(self, *a, **k); _hs.append(self)
H.__init__ = _ni
atexit.register(lambda: [h.kill() for h in _hs])
