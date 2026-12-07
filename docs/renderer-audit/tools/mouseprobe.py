#!/usr/bin/env python3
"""mouseprobe.py OUT_DIR : which mouse reports do WezTerm and xterm send for the horizontal wheel
(X buttons 6/7) and Shift+wheel? Starts each terminal on a private Xvfb, runs a tiny reader that
turns on SGR mouse reporting (1000/1006) and logs the raw bytes, clicks with xdotool, then stops
everything by PID. Evidence for the run-6 terminal limits. Run 6."""
import os
import subprocess
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import ralib as R  # noqa: E402

READER = r'''
import os, sys, termios, tty, select, time
fd = sys.stdin.fileno()
old = termios.tcgetattr(fd)
tty.setraw(fd)
sys.stdout.write("\x1b[?1000h\x1b[?1002h\x1b[?1006h"); sys.stdout.flush()
out = open(sys.argv[1], "wb")
t0 = time.time()
while time.time() - t0 < float(sys.argv[2]):
    r, _, _ = select.select([fd], [], [], 0.2)
    if r:
        out.write(os.read(fd, 1024)); out.flush()
sys.stdout.write("\x1b[?1006l\x1b[?1002l\x1b[?1000l"); sys.stdout.flush()
termios.tcsetattr(fd, termios.TCSADRAIN, old)
'''


def probe(term, out_dir):
    log = os.path.join(out_dir, f"{term}.bytes")
    rd = os.path.join(out_dir, "reader.py")
    with open(rd, "w") as fh:
        fh.write(READER)
    xp, disp = R.start_xvfb(1000, 700)
    home = os.path.join(out_dir, "home-" + term)
    os.makedirs(home, exist_ok=True)
    cmd = f"python3 -I {R.q(rd)} {R.q(log)} 14"
    if term == "wezterm":
        cfg = os.path.join(out_dir, "wez.lua")
        with open(cfg, "w") as fh:
            fh.write("return { front_end = 'Software', enable_wayland = false, check_for_updates = false }\n")
        argv = ["wezterm", "--config-file", cfg, "start", "--always-new-process", "--", "sh", "-c", cmd]
    else:
        argv = ["xterm", "-geometry", "80x24+0+0", "-e", "sh", "-c", cmd]
    env = R.clean_env(DISPLAY=disp, HOME=home, XDG_RUNTIME_DIR=out_dir)
    tp = R.spawn(term, argv, env)
    wid = R.find_window(disp, timeout=20)
    time.sleep(3)
    R.xdo(disp, "mousemove", "--window", wid, "300", "200")
    seq = []
    for name, btn, shift in (("hwheel-right(7)", "7", False), ("hwheel-left(6)", "6", False),
                             ("wheel-down(5)", "5", False), ("shift+wheel-down", "5", True)):
        if shift:
            R.xdo(disp, "keydown", "shift")
        R.xdo(disp, "click", btn)
        if shift:
            R.xdo(disp, "keyup", "shift")
        seq.append(name)
        time.sleep(1.0)
    time.sleep(11)
    R.stop(tp)
    R.stop(xp)
    data = open(log, "rb").read() if os.path.exists(log) else b""
    return seq, data


def main():
    out = os.path.abspath(sys.argv[1])
    os.makedirs(out, exist_ok=True)
    for term in ("wezterm", "xterm"):
        seq, data = probe(term, out)
        print(term, "sent in order:", seq, "-> bytes:", repr(data))


if __name__ == "__main__":
    main()
