"""B7/W1 harness helpers. exec'd after a4.py-style import of pty_drive."""
import sys, re, os, time, tempfile, subprocess, socket, signal, threading
_argv = sys.argv; sys.argv = ["pty_drive", "lib"]
HERE = os.path.dirname(os.path.abspath(__file__))
exec(open(os.path.join(HERE, "pty_drive.py")).read())
sys.argv = _argv
HERE = os.path.dirname(os.path.abspath(__file__))
RES = []
def check(name, ok, info=""):
    RES.append((name, ok)); print(("PASS " if ok else "FAIL ") + name + ((" :: " + str(info)) if (info and not ok) or os.environ.get("V") else ""), flush=True)
def freeport():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p
def press(x, y, b=0): return b"\x1b[<%d;%d;%dM" % (b, x, y)
def release(x, y, b=0): return b"\x1b[<%d;%d;%dm" % (b, x, y)
def clk(x, y): return press(x, y) + release(x, y)
def wheel(x, y, up=True): return b"\x1b[<%d;%d;%dM" % (64 if up else 65, x, y)
def cpu(pid):
    f = open("/proc/%d/stat" % pid).read().rsplit(")", 1)[1].split(); return int(f[11]) + int(f[12])
class Env:
    def __init__(s, d=None, intercept=False):
        s.d = d or tempfile.mkdtemp(prefix="hexeb7"); s.port = freeport(); s.oport = freeport(); s.tport = freeport()
        os.makedirs(s.d + "/cfg", exist_ok=True)
        open(s.d + "/cfg/config.toml", "w").write('[proxy]\nlisten = "127.0.0.1:%d"\nintercept_on_start = %s\nupstream_tls_verify = false\n' % (s.port, "true" if intercept else "false"))
        s.procs = []
        s.origin(s.oport)
        if os.path.exists("/tmp/b7/c.pem"): s.origin(s.tport, "/tmp/b7/c.pem", "/tmp/b7/k.pem")
    def origin(s, port, *tls):
        p = subprocess.Popen([sys.executable, "-I", HERE + "/b7_origin.py", str(port), *tls]); s.procs.append(p); time.sleep(.5)
    def start(s, r=40, c=140):
        ARGS[:] = ["--log-dir", s.d + "/log", "--config-dir", s.d + "/cfg", "--data-dir", s.d + "/data"]
        s.s = Sess(r, c); s.s.pump(1.0); return s.s
    def curl(s, path, *a, bg=False, https=False, t=20):
        cmd = ["curl", "-s", "-m", str(t), "-x", "http://127.0.0.1:%d" % s.port, *a,
               ("https://localhost:%d" % s.tport if https else "http://127.0.0.1:%d" % s.oport) + path]
        if https: cmd[1:1] = ["--cacert", s.d + "/ca.pem"]
        return subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE) if bg else subprocess.run(cmd, capture_output=True)
    def close(s):
        for p in s.procs: p.kill()
def screen(s): return s.scr.text()
def has(s, *needles): t = screen(s); return all(n in t for n in needles)
def lines(s): return screen(s).splitlines()
