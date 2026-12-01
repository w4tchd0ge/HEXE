import sys, signal, termios, random
sys.path.insert(0, "/home/user/HEXE/.claude/worktrees/agent-a22252501133982ef/scripts/qa")
from smash4_lib import *

def check(h, label):
    h.pump(1.0)
    # wait for exit
    t0 = time.time(); st = None
    while time.time() - t0 < 6:
        r, st = os.waitpid(h.t.pid, os.WNOHANG)
        if r: break
        h.pump(0.1)
    else:
        print(label, "DID NOT EXIT"); h.close(); return
    h.pump(0.3)
    modes, kb = h.modes()
    on = sorted(k for k, v in modes.items() if v and k != 25)
    lflag = termios.tcgetattr(h.t.fd)[3]
    raw = not (lflag & termios.ICANON) or not (lflag & termios.ECHO)
    print("%-26s exit=%s still-on-modes=%s cursor_shown=%s kitty=%s termios_raw=%s" % (label, os.waitstatus_to_exitcode(st), on, modes.get(25), kb, raw))

def newh():
    h = start(n=2); to_recast(h); return h

for sig in (signal.SIGTERM, signal.SIGHUP, signal.SIGINT, signal.SIGQUIT, signal.SIGTSTP):
    h = newh()
    os.kill(h.t.pid, sig)
    if sig == signal.SIGTSTP:
        h.pump(1); os.kill(h.t.pid, signal.SIGCONT); h.pump(1)
        print("SIGTSTP/CONT alive", h.alive(), "modes", h.modes()[0].get(1049)); h.close(); continue
    check(h, sig.name)
    h.close()
h = newh()
h.send(b"\x11", 0.5); h.send(b"\r", 0.3); h.send(b"y", 0.3)
check(h, "ctrl+q enter/y")
h = newh()
h.blast(bytes(random.Random(7).randrange(256) for _ in range(20000)))
check(h, "random bytes 20000")
h = newh()
os.close(h.t.fd) if False else None
# stdin EOF-ish: close the master side
import pty
os.close(h.t.fd); time.sleep(1.5)
try:
    r, st = os.waitpid(h.t.pid, os.WNOHANG); print("master closed: exited" if r else "master closed: STILL RUNNING")
    if not r: os.kill(h.t.pid, 9)
except Exception as e: print(e)
stop()
