#!/usr/bin/env python3
"""Byte-transparent pty relay: terminal <-> child, plus key injection from a FIFO.

Used where no X input exists (foot in headless cage). It does no terminal
emulation (unlike tmux): every byte, escape sequence, Sixel/kitty payload and
query reply passes through unchanged, and window size (cells and pixels) is
copied to the child's pty on SIGWINCH.

usage: ptyrelay.py FIFO -- argv...
Bytes written to FIFO are fed to the child as if typed.
"""
import fcntl
import os
import pty
import select
import signal
import sys
import termios
import tty


def copy_winsize(src_fd, dst_fd):
    try:
        ws = fcntl.ioctl(src_fd, termios.TIOCGWINSZ, b"\0" * 8)
        fcntl.ioctl(dst_fd, termios.TIOCSWINSZ, ws)
    except OSError:
        pass


def main():
    fifo = sys.argv[1]
    argv = sys.argv[sys.argv.index("--") + 1:]
    if not os.path.exists(fifo):
        os.mkfifo(fifo)
    pid, master = pty.fork()
    if pid == 0:
        os.execvp(argv[0], argv)
    copy_winsize(0, master)
    signal.signal(signal.SIGWINCH, lambda *_: (copy_winsize(0, master), os.kill(pid, signal.SIGWINCH)))
    old = termios.tcgetattr(0)
    tty.setraw(0)
    ffd = os.open(fifo, os.O_RDWR | os.O_NONBLOCK)
    try:
        while True:
            try:
                r, _, _ = select.select([0, master, ffd], [], [], 0.5)
            except InterruptedError:
                continue
            if master in r:
                try:
                    data = os.read(master, 65536)
                except OSError:
                    break
                if not data:
                    break
                os.write(1, data)
            for fd in (0, ffd):
                if fd in r:
                    try:
                        data = os.read(fd, 4096)
                    except BlockingIOError:
                        data = b""
                    if data:
                        os.write(master, data)
            done, _ = os.waitpid(pid, os.WNOHANG)
            if done:
                break
    finally:
        termios.tcsetattr(0, termios.TCSADRAIN, old)


if __name__ == "__main__":
    main()
