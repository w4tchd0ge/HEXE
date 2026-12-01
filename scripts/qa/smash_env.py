import sys, subprocess, re, time, os
sys.path.insert(0, "/home/user/HEXE/.claude/worktrees/agent-a22252501133982ef/scripts/qa")
from smash_lib import *

W = "/home/user/HEXE/.claude/worktrees/agent-a22252501133982ef"
_srv = []


def server():
    if not _srv:
        os.makedirs(W + "/target/a6tmp", exist_ok=True)
        _srv.append(subprocess.Popen(["python3", "-m", "http.server", "18931", "--bind", "127.0.0.1"], cwd=W + "/target/a6tmp", stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL))
        time.sleep(1)


def stop():
    for s in _srv:
        s.kill()


def start(rows=40, cols=120, n=8, kbd=True, env=None, cfg=""):
    server()
    h = H(rows, cols, kbd=kbd, env=env, extra_cfg=cfg)
    port = re.search(r"127\.0\.0\.1:(\d+)", h.screen()).group(1)
    for i in range(n):
        subprocess.run(["curl", "-s", "-o", "/dev/null", "-x", "http://127.0.0.1:" + port, "http://127.0.0.1:18931/?q=%d" % i], timeout=10)
    h.pump(1)
    return h


def to_recast(h):
    h.send(b"j", 0.2)
    h.send(b"\x12", 0.5)      # ctrl+r  send to recast
    h.send(b"\x1bR", 0.6)     # alt+shift+r go to recast
    return h


def req_pane(h):
    half = h.cols // 2
    return "\n".join(l[:half] for l in h.screen().split("\n"))


# encodings
K_PREV = b"\x1b[44:60;6u"     # kitty ctrl+shift+, with alternate keys
K_NEXT = b"\x1b[46:62;6u"
K_PREV2 = b"\x1b[44;6u"
K_NEXT2 = b"\x1b[46;6u"
L_PREV = b"<"
L_NEXT = b">"
A_PREV = b"\x1b<"             # alt+shift+, legacy (ESC <)
A_NEXT = b"\x1b>"
