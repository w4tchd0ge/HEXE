"""EG2 QA harness: drive a hexe binary inside a private tmux server (-L socket).

Only loopback targets. Never touches X (DISPLAY is unset for the child).
Usage from a scenario: `from eg2lib import *`.
"""
import os, re, subprocess, sys, time, shutil, signal

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, "..", ".."))
QA = os.path.join(REPO, "target", "qa-eg2")
MINE = os.path.join(REPO, "target", "debug", "hexe")
REF = "/home/user/HEXE/.claude/worktrees/coordinator/target/debug/hexe"
XML1 = os.path.join(QA, "scan1.xml")
XML2 = os.path.join(QA, "scan2.xml")


def sh(*a, **k):
    return subprocess.run(a, capture_output=True, text=True, **k)


class App:
    def __init__(self, binary, sock, port, d, shell="lens", rows=45, cols=160, project=None, fresh=True, extra_cfg=""):
        self.bin, self.sock, self.port, self.d = binary, sock, port, d
        self.rows, self.cols = rows, cols
        self.project = project or os.path.join(d, "proj")
        if fresh and os.path.exists(d):
            shutil.rmtree(d)
        os.makedirs(d + "/cfg", exist_ok=True)
        os.makedirs(d + "/data", exist_ok=True)
        os.makedirs(d + "/log", exist_ok=True)
        with open(d + "/cfg/config.toml", "w") as f:
            f.write('[proxy]\nlisten = "127.0.0.1:%d"\nupstream_tls_verify = false\n[ui]\nshell = "%s"\n%s' % (port, shell, extra_cfg))
        self.out = []

    def tm(self, *a):
        return sh("tmux", "-L", self.sock, *a)

    def start(self, wait=3.0, project=None):
        cmd = "env -u DISPLAY HEXE_KEYCHAIN=memory XDG_STATE_HOME=%s/state %s --config-dir %s/cfg --data-dir %s/data --log-dir %s/log --project %s" % (
            self.d, self.bin, self.d, self.d, self.d, project or self.project)
        self.tm("new-session", "-d", "-s", "qa", "-x", str(self.cols), "-y", str(self.rows), cmd)
        time.sleep(wait)

    def pid(self):
        r = self.tm("list-panes", "-t", "qa", "-F", "#{pane_pid}")
        try:
            return int(r.stdout.strip())
        except ValueError:
            return None

    def alive(self):
        return self.tm("has-session", "-t", "qa").returncode == 0

    def key(self, *keys, t=0.6):
        self.tm("send-keys", "-t", "qa", *keys)
        time.sleep(t)

    def text(self, s, t=0.5):
        self.tm("send-keys", "-t", "qa", "-l", s)
        time.sleep(t)

    def click(self, x, y, b=0, t=0.7):
        self.tm("send-keys", "-t", "qa", "-l", "\x1b[<%d;%d;%dM\x1b[<%d;%d;%dm" % (b, x, y, b, x, y))
        time.sleep(t)

    def screen(self):
        return self.tm("capture-pane", "-p", "-t", "qa").stdout

    def snap(self, label, rows=None):
        s = self.screen()
        if rows:
            s = "\n".join(s.splitlines()[rows[0]:rows[1]])
        self.out.append("=== " + label + "\n" + s)
        return s

    def walkthrough(self):
        time.sleep(1.0)
        for _ in range(2):
            self.key("Escape", t=0.6)

    def goto(self, letter):
        self.key("C-g", t=0.5)
        self.key(letter, t=0.7)

    def import_scan(self, path):
        self.key("i", t=0.6)
        self.text(path)
        self.key("Enter", t=1.2)

    def rss_cpu(self):
        # the app is the child of the tmux pane shell: find hexe pid
        r = sh("pgrep", "-f", "%s --config-dir %s/cfg" % (self.bin, self.d))
        pids = [int(x) for x in r.stdout.split()]
        for p in pids:
            try:
                comm = open("/proc/%d/comm" % p).read().strip()
            except OSError:
                continue
            if comm == "hexe":
                st = open("/proc/%d/stat" % p).read().rsplit(")", 1)[1].split()
                rss = int(open("/proc/%d/statm" % p).read().split()[1]) * 4096 // 1024
                return p, int(st[11]) + int(st[12]), rss
        return None, 0, 0

    def kill(self):
        self.tm("kill-session", "-t", "qa")

    def dump(self, path=None):
        path = path or (self.d + "/out.txt")
        with open(path, "w") as f:
            f.write("\n".join(self.out))


def proxy_get(port, url, *hdr):
    a = ["curl", "-s", "-m", "10", "-x", "http://127.0.0.1:%d" % port, url]
    for h in hdr:
        a += ["-H", h]
    return sh(*a).stdout
