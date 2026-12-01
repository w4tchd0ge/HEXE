#!/usr/bin/env python3
"""S4 Jobs QA helpers (builds on b5lib; state under target/qa/s4, fake tools on PATH)."""
import os, stat, shutil
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "b5lib.py")).read())
QA = os.path.join(ROOT, "target", "qa", "s4")
for d in ("home", "tmp", "cfg", "data", "log", "bin"):
    os.makedirs(QA + "/" + d, exist_ok=True)
SYSPATH = "/usr/local/bin:/usr/bin:/bin"
PATHENV = QA + "/bin:" + QA + "/sysbin"   # never the real nmap/ffuf: only fakes and these utils
for _u in ("sh", "bash", "sleep", "python3", "setsid", "env", "echo", "cat", "ln", "mkdir", "rm", "ls", "seq", "head", "yes", "printf", "dirname", "kill", "date", "touch", "id", "tr", "pwd", "nohup", "timeout", "true", "false", "wc", "stat", "readlink", "sed", "awk", "sort", "tail", "cut", "dd", "tee", "basename"):
    for _d in ("/usr/bin", "/bin"):
        if os.path.exists(_d + "/" + _u):
            os.makedirs(QA + "/sysbin", exist_ok=True)
            if not os.path.lexists(QA + "/sysbin/" + _u): os.symlink(_d + "/" + _u, QA + "/sysbin/" + _u)
            break


def fresh(scope=None):
    for d in ("data", "log", "tmp", "home"):
        shutil.rmtree(QA + "/" + d, ignore_errors=True); os.makedirs(QA + "/" + d)
    for f in ("argv.log", "pids.log"):
        try: os.unlink(QA + "/" + f)
        except OSError: pass
    shutil.rmtree(QA + "/bin", ignore_errors=True); os.makedirs(QA + "/bin")
    if scope is not None:
        os.makedirs(QA + "/data/projects/default", exist_ok=True)
        open(QA + "/data/projects/default/scope.toml", "w").write(scope)


def fake(name, body, interp="/bin/sh"):
    p = QA + "/bin/" + name
    for _ in range(20):
        try:
            with open(p, "w") as f: f.write("#!%s\n%s\n" % (interp, body))
            os.chmod(p, 0o755); break
        except OSError: time.sleep(.1)
    return p


def argvlog(): return QA + "/argv.log"


def mk(rows=40, cols=120, jobs_cfg="", extra_cfg="", env=None, **k):
    p = freeport()
    cfg = '[proxy]\nlisten = "127.0.0.1:%d"\nupstream_tls_verify = false\n%s\n[jobs]\n%s\n' % (p, extra_cfg, jobs_cfg)
    e = {"PATH": PATHENV, "QA_DIR": QA}; e.update(env or {})
    s = S(rows, cols, cfg=cfg, env=e, **k); s.port = p; return s


def sh(s, title="", rows=None):
    print("=" * 6, title, "=" * 6)
    for i, l in enumerate(s.sc.lines()):
        if rows and not (rows[0] <= i + 1 <= rows[1]): continue
        print("%2d %s" % (i + 1, l))


def has(s, *t):
    x = s.sc.text(); return all(a in x for a in t)


def tools(s):
    s.send(b"\x1bJ", .6)   # Alt+Shift+J


def pg(pat):
    """Pids whose cmdline starts with pat (regex, anchored): never matches shells quoting it."""
    r = subprocess.run(["pgrep", "-f", "^" + pat], capture_output=True, text=True)
    return [int(x) for x in r.stdout.split() if int(x) != os.getpid()]


def quit_(s):
    s.send(b"\x11", .5); s.send(b"\r", 1.5)


def kill(s):
    try: os.kill(s.pid, 9)
    except Exception: pass


def find(s, text, nth=0, ymin=1):
    out = []
    for y, l in enumerate(s.sc.lines()):
        if y + 1 < ymin: continue
        i = l.find(text)
        while i >= 0:
            out.append((i + 1, y + 1)); i = l.find(text, i + 1)
    return out[nth] if len(out) > nth else None


def click_text(s, text, nth=0, dx=1, t=.6, ymin=1):
    p = find(s, text, nth, ymin)
    if not p: return False
    s.send(b"\x1b[<0;%d;%dM\x1b[<0;%d;%dm" % (p[0] + dx, p[1], p[0] + dx, p[1]), t); return True


def rclick_text(s, text, nth=0, dx=1, t=.6, ymin=1):
    p = find(s, text, nth, ymin)
    if not p: return False
    s.send(b"\x1b[<2;%d;%dM\x1b[<2;%d;%dm" % (p[0] + dx, p[1], p[0] + dx, p[1]), t); return True


def dclick_text(s, text, nth=0, dx=1):
    p = find(s, text, nth)
    if not p: return False
    for _ in range(2): s.send(b"\x1b[<0;%d;%dM\x1b[<0;%d;%dm" % (p[0] + dx, p[1], p[0] + dx, p[1]), .05)
    s.pump(.6); return True


LEFT, RIGHT, ENTER, TAB, ESC, DEL = b"\x1b[D", b"\x1b[C", b"\r", b"\t", b"\x1b", b"\x1b[3~"


def run_job(s, tool, target, wordlist=None, t=1.2, review=True):
    """From the Jobs panel: open the form, pick tool by chip click, type target, Enter (review)."""
    s.send(b"n", .5)
    click_text(s, tool, ymin=11, t=.3)
    s.send(TAB, .1)  # focus Target
    s.send(b"\x15", .05); s.send(target.encode(), .2)
    if wordlist is not None:
        s.send(TAB, .2); s.send(b"\x15", .05); s.send(wordlist.encode(), .2)
    s.send(ENTER, .6)


def confirm(s, t=1.0, oos=False):
    if oos: s.send(TAB, .2)
    s.send(ENTER, t)


ALT_Z = b"\x1bz"


def alive(pidfile=None):
    """Live (non-zombie) pids recorded in pids.log."""
    pidfile = pidfile or QA + "/pids.log"
    out = []
    if not os.path.exists(pidfile): return out
    for l in open(pidfile):
        p = l.split()
        if len(p) < 2 or not p[1].isdigit(): continue
        try:
            st = open("/proc/%s/stat" % p[1]).read().rsplit(")", 1)[1].split()[0]
            if st != "Z": out.append((p[0], int(p[1])))
        except OSError: pass
    return out


def reap_all():
    for _, p in alive():
        try: os.kill(p, 9)
        except OSError: pass


TREE = r'''echo "nmap $@" >> $QA_DIR/argv.log
echo "main $$" >> $QA_DIR/pids.log
sh -c 'echo "grandchild $$" >> $QA_DIR/pids.log; exec sleep 7773' &
setsid sh -c 'echo "setsid $$" >> $QA_DIR/pids.log; exec sleep 7774' &
setsid -f sh -c 'echo "setsidf $$" >> $QA_DIR/pids.log; exec sleep 7775' &
sh -c 'trap "" TERM; echo "ign $$" >> $QA_DIR/pids.log; while :; do sleep 1; done' &
(trap "" TERM HUP; echo "daemon $$" >> $QA_DIR/pids.log; exec sleep 7776) &
%s
echo started
sleep 7777
'''
