#!/usr/bin/env python3
"""A6: Ctrl+Z byte and SIGTSTP/SIGCONT during the probe; quit leaves the pty sane; unterminated paste then terminated."""
import sys, os; sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from A6_lib import *
def stat(pid): return open("/proc/%d/stat" % pid).read().split(")")[1].split()[0]
t = T(); t.pump(.3)
t.send(b"\x1a", .3); print("^Z byte: state", stat(t.pid), "(S=running, T=stopped)")
os.kill(t.pid, signal.SIGTSTP); t.pump(.3); print("SIGTSTP at .6s: state", stat(t.pid))
t.pump(1.6)  # the probe cap passes while stopped
os.kill(t.pid, signal.SIGCONT); t.pump(.5); print("after SIGCONT: state", stat(t.pid))
n = len(t.raw); t.send(b"?", .5); print("responsive to ? after fg:", b"shortcuts" in t.raw[n:])
t.send(b"\x1b", .3); n = len(t.raw); t.send(b"\x11", .5); print("quit dialog:", b"Quit" in t.raw[n:])
t.send(b"\r", .2); st = t.wait(3); print("exit", st)
print("alt screen left:", t.raw.rfind(b"\x1b[?1049l") > t.raw.rfind(b"\x1b[?1049h"), " leftover echo state ok:", bool(termios.tcgetattr(t.fd)[3] & termios.ECHO) and bool(termios.tcgetattr(t.fd)[3] & termios.ICANON))
t.kill()
print("== unterminated paste for 3s, then end")
t = T(); t.pump(.3); t.send(b"\x10", .2); t.send(b"\x1b[200~" + b"p" * 20000, 3)
print(" alive", t.alive, "rss", t.rss()); t.send(b"\x1b[201~", .5); print(" paste visible:", "pppp" in t.text())
t.send(b"\x1b", .3); n = len(t.raw); t.send(b"\x11", .6); print(" quit dialog:", b"Quit" in t.raw[n:]); t.kill()
