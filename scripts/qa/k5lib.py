"""K5 harness helpers: temp env, mock interactsh process, hexe session. exec'd like b7lib."""
import sys, os, re, time, json, tempfile, subprocess, urllib.request
_a = sys.argv; HERE0 = os.environ.get("QA_DIR") or os.path.dirname(os.path.abspath(__file__))
exec(open(os.path.join(HERE0, "b7lib.py")).read()); sys.argv = _a
ALT_C = b"\x1bc"; ALT_SC = b"\x1bC"; F5 = b"\x1b[15~"; ALT_R = b"\x1b[1;3C"; ALT_L = b"\x1b[1;3D"; ENTER = b"\r"; ESC = b"\x1b"
def ctl(port, path, body=None):
    r = urllib.request.Request("http://127.0.0.1:%d%s" % (port, path), data=(json.dumps(body).encode() if body is not None else (b"" if path.startswith("/_r") else None)), method="POST" if (body is not None or path.startswith("/_r")) else "GET")
    return json.loads(urllib.request.urlopen(r, timeout=5).read() or b"{}")
class K:
    """One isolated run: mock server + config + data dir. Restartable hexe."""
    def __init__(s, server=None, extra="", mock=True, token=None, poll=1, d=None):
        s.d = d or tempfile.mkdtemp(prefix="hexek5"); s.mport = freeport(); s.procs = []; s.s = None
        os.makedirs(s.d + "/cfg", exist_ok=True)
        if mock: s.mock(token)
        url = server or "http://localhost:%d" % s.mport
        s.cfg = '[proxy]\nlisten = "127.0.0.1:%d"\n[oracle]\nbackend = "interactsh"\nserver_url = "%s"\npoll_interval_secs = %d\n%s' % (freeport(), url, poll, extra)
        open(s.d + "/cfg/config.toml", "w").write(s.cfg)
    def mock(s, token=None):
        p = subprocess.Popen([sys.executable, "-I", HERE0 + "/k5_mock.py", str(s.mport)] + ([token] if token else [])); s.procs.append(p); s.mp = p; time.sleep(.6)
    def stats(s): return ctl(s.mport, "/_stats")
    def start(s, r=40, c=140, wait=1.5):
        ARGS[:] = ["--log-dir", s.d + "/log", "--config-dir", s.d + "/cfg", "--data-dir", s.d + "/data"]
        s.s = Sess(r, c); s.s.pump(wait); return s.s
    def stop(s):
        s.s.quit(); r = s.s.finish(); return r
    def close(s):
        try:
            if s.s and s.s.alive(): os.kill(s.s.pid, 9)
        except Exception: pass
        for p in s.procs: p.kill()
    def log(s):
        out = ""
        for r, _, fs in os.walk(s.d + "/log"):
            for f in fs: out += open(os.path.join(r, f), errors="replace").read()
        return out
def payload_of(s):
    m = re.search(r"([0-9a-v]{20}[0-9a-z]{13})(?:\.[\w.-]+)?", screen(s)); return m
