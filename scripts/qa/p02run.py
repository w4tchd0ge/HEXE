#!/usr/bin/env python3
"""P0.2 QA (QA-2431): start hexe on throwaway dirs under /tmp/p02, cast curl
commands in new Recast tabs (lens shell, keyboard + one click), print the bytes
the loopback echo targets RECEIVED.

usage: p02run.py SCOPE_TOML_FILE [WIDTH] -- 'curl ...' ['curl ...' ...]
Echo targets (scripts/qa/p02_redir.py): A 127.0.0.1:19001 (A.log), B 127.0.0.2:19002 (B.log).
"""
import os, sys, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import p02lib as p

LOGS = {"A": "/tmp/p02/A.log", "B": "/tmp/p02/B.log"}


def size(f):
    return os.path.getsize(f) if os.path.exists(f) else 0


def cast(curl, wait=1.8, shot=True):
    before = {k: size(v) for k, v in LOGS.items()}
    p.keys("Escape")
    p.palette("Go to Recast")
    p.keys("C-n")
    f = p.find("Request")
    p.click(*((f[0] + 8, f[1] + 2) if f else (10, 5)))
    p.sh("tmux", "set-buffer", curl)
    p.sh("tmux", "paste-buffer", "-p", "-t", p.S)
    time.sleep(0.5)
    f = p.find("[ Cast ]")
    if f:
        p.click(f[0] + 2, f[1], wait)
    else:  # classic shell has no cast button: Ctrl+Space
        p.keys("C-Space", d=wait)
    out = {}
    for k, v in LOGS.items():
        out[k] = open(v, "rb").read()[before[k]:].decode("latin1")
    return out


def main():
    scope = sys.argv[1]
    sep = sys.argv.index("--")
    width = int(sys.argv[2]) if sep > 2 else 120
    cases = sys.argv[sep + 1:]
    open("/tmp/p02/proj/scope.toml", "w").write(open(scope).read() if scope != "-" else "")
    p.start(width, 40)
    p.keys("Enter")
    for c in cases:
        r = cast(c)
        print("###", c)
        for k, v in r.items():
            if v:
                print("--", k, "received:\n" + v.replace("\r", ""))
        print(p.scr())
    p.stop()


if __name__ == "__main__":
    main()
