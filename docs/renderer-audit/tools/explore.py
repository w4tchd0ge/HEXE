#!/usr/bin/env python3
"""Interactive exploration helper: start one session, then read commands from a FIFO.

usage: explore.py SCRATCH TERMINAL [tmux] [font] [WxH]
commands (one per line, written to SCRATCH/cmd.fifo):
  key <k> [n]      send a key (see hexe_session.Session.key)
  curl <path>      fetch http://127.0.0.1:<server>/<path> through HEXE's proxy
  shot <name>      screenshot to SCRATCH/<name>.png
  resize <w> <h>   resize the terminal window
  click <x> <y>    left click (X terminals)
  quit             stop everything
"""
import os
import subprocess
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import ralib as R  # noqa: E402
from hexe_session import Session  # noqa: E402


def main():
    scratch, term = sys.argv[1], sys.argv[2]
    tmux = sys.argv[3] if len(sys.argv) > 3 else "none"
    font = float(sys.argv[4]) if len(sys.argv) > 4 else 11
    scr = tuple(int(x) for x in sys.argv[5].split("x")) if len(sys.argv) > 5 else (1920, 1080)
    os.makedirs(scratch, exist_ok=True)
    srv, port = R.start_server()
    pport = R.free_port()
    s = Session({"terminal": term, "tmux": tmux, "font": font, "screen": scr, "scratch": scratch,
                 "settings": {}}, pport)
    try:
        s.start()
        fifo = os.path.join(scratch, "cmd.fifo")
        if os.path.exists(fifo):
            os.unlink(fifo)
        os.mkfifo(fifo)
        R.log("ready", port, pport, s.display, s.wl, s.tty_size())
        while True:
            with open(fifo) as fh:
                for line in fh:
                    parts = line.split()
                    if not parts:
                        continue
                    c = parts[0]
                    if c == "key":
                        s.key(parts[1], int(parts[2]) if len(parts) > 2 else 1)
                    elif c == "curl":
                        r = subprocess.run(["curl", "-s", "-o", "/dev/null", "-w", "%{http_code}",
                                            "-x", f"http://127.0.0.1:{pport}",
                                            f"http://127.0.0.1:{port}/{parts[1]}"],
                                           capture_output=True, text=True, env=R.clean_env())
                        R.log("curl", parts[1], r.stdout)
                    elif c == "shot":
                        s.shot(os.path.join(scratch, parts[1] + ".png"))
                        R.log("shot", parts[1])
                    elif c == "resize":
                        s.resize_window(int(parts[1]), int(parts[2]))
                    elif c == "click":
                        s.click(int(parts[1]), int(parts[2]))
                    elif c == "quit":
                        return
    finally:
        s.stop()
        R.stop_all()


if __name__ == "__main__":
    main()
