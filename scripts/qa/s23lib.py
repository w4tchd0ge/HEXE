#!/usr/bin/env python3
"""S2/S3 QA helpers. State under target/qa/b5 (HOME, TMPDIR, cfg, data, log) and
target/qa/s23 (fixtures, fake tools that log argv). Import via exec()."""
import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "e5lib.py")).read())
Q = os.path.join(ROOT, "target", "qa", "s23")
ARGV = Q + "/argv.log"
WL = Q + "/wl"
if os.environ.get("S23_ID"):
    QA = os.path.join(ROOT, "target", "qa", "s23_" + os.environ["S23_ID"])
    for d in ("home", "tmp", "cfg", "data", "log"): os.makedirs(QA + "/" + d, exist_ok=True)
    ARGV = QA + "/argv.log"; WL = QA + "/wl"
subprocess.run([sys.executable, "-I", HERE + "/s23_fixtures.py", Q], check=True, capture_output=True)


def fresh():
    import shutil
    for d in ("data", "log", "tmp", "home"):
        shutil.rmtree(QA + "/" + d, ignore_errors=True); os.makedirs(QA + "/" + d)
    try: os.remove(ARGV)
    except OSError: pass
    os.makedirs(WL, exist_ok=True)
    for n in ("common.txt", "raft.txt", "users.txt"): open(WL + "/" + n, "w").write("a\nb\n")


def argv_log():
    try: return open(ARGV, "rb").read().decode("utf-8", "replace").splitlines()
    except OSError: return []


def boot(rows=40, cols=120, scope=None, keep=False, altffuf=False, tools=("nmap", "ffuf", "sslscan", "nxc", "swaks", "smtp-user-enum"), wordlists=True, extra_cfg="", **k):
    if not keep: fresh()
    if scope is not None:
        os.makedirs(QA + '/data/projects/default', exist_ok=True); open(QA + '/data/projects/default/scope.toml', 'w').write(scope)
    import shutil
    bd = QA + "/pathbin"; shutil.rmtree(bd, ignore_errors=True); os.makedirs(bd)
    for t in tools: os.symlink(Q + "/bin/" + t, bd + "/" + t)
    if altffuf:
        os.makedirs(QA + "/alt", exist_ok=True); _sh.copy(Q + "/bin/ffuf", QA + "/alt/ffuf"); os.chmod(QA + "/alt/ffuf", 0o755)
    wl = ""
    if wordlists:
        wl = '[wordlists]\ncommon = "%s/common.txt"\nraft-small-directories = "%s/raft.txt"\nsmtp-users = "%s/users.txt"\n' % (WL, WL, WL)
    # real scanners may exist in /usr/bin: keep them OFF the PATH (only python3 for the fake tools)
    pb = QA + "/pybin"; _sh.rmtree(pb, ignore_errors=True); os.makedirs(pb); os.symlink(sys.executable if os.path.exists(sys.executable) else "/usr/bin/python3", pb + "/python3")
    env = {"PATH": (QA + "/alt:" if altffuf else "") + bd + ":" + pb, "S23_ARGV": ARGV}
    env.update(k.pop("env", {}))
    p = freeport()
    cfg = '[proxy]\nlisten = "127.0.0.1:%d"\nupstream_tls_verify = false\n%s\n%s' % (p, wl, extra_cfg)
    s = S(rows, cols, cfg=cfg, env=env, **k); s.port = p; s.bd = bd
    return s


def setcfg(extra):
    open(QA + "/cfg/config.toml", "a").write("\n" + extra + "\n")


def sh(s, title="", rows=None):
    print("=" * 6, title, "=" * 6)
    for i, l in enumerate(s.sc.lines()):
        if rows and not (rows[0] <= i + 1 <= rows[1]): continue
        print("%2d %s" % (i + 1, l))


ENTER = b"\r"; ESC = b"\x1b"; DOWN = b"\x1b[B"; UP = b"\x1b[A"; RIGHT = b"\x1b[C"; LEFT = b"\x1b[D"


def import_file(s, path):
    s.send(b"i", .4); s.paste(path.encode(), .3); s.send(ENTER, 1.5)


def to_services(s):
    s.send(b"\x1b5", .5)
    for x, y in s.find(r"Services"):
        if y == 2: s.click(x + 2, y, t=.5); break
    return s


def pick(s, ip, svc_idx):
    """filter to one host (exact ip), select its svc_idx-th service (0-based), None = the host row"""
    s.send(b"/", .3)
    s.send(b"\x15", .1)  # ctrl+u clear
    s.send(ip.encode(), .3); s.send(ENTER, .5)
    s.send(b"\x1b[H", .2)  # Home: top of list (host row)
    # first row is the host
    n = 0 if svc_idx is None else svc_idx + 1
    for _ in range(n): s.send(DOWN, .12)


def open_run(s):
    s.send(b"\x1bm", .6); s.send(ENTER, .8)


SCOPE42 = '[[include]]\nhost = "192.0.2.42"\n\n[[include]]\nhost = "a.example.test"\n'
def real_argv():
    return [l for l in argv_log() if "version" not in l and l not in ("ffuf\t-V", "smtp-user-enum\t-h")]
def wcfg(s, extra):
    """rewrite config.toml with new wordlists/extra (hot reload)"""
    open(QA + "/cfg/config.toml", "w").write('[proxy]\nlisten = "127.0.0.1:%d"\nupstream_tls_verify = false\n%s\n' % (s.port, extra))
