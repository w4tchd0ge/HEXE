import sys, signal, termios, random, glob
sys.path.insert(0, "/home/user/HEXE/.claude/worktrees/agent-a22252501133982ef/scripts/qa")
from smash4_lib import *
res = {}
for seed in range(24):
    rnd = random.Random(seed)
    h = start(n=2)
    if seed % 2: to_recast(h)
    kind = seed % 3
    if kind == 0: data = bytes(rnd.randrange(256) for _ in range(30000))
    elif kind == 1: data = b"".join(rnd.choice([b"\x1b[", b"\x1b", b"\x1b]", b"<", b";", b"M", b"u", b"~", b"\x1b[<", b"\x1b[200~", b"\x1b[201~", b"%d" % rnd.randrange(70000), b"\x80", b"\xff", b"\x11", b"\r", b"y"]) for _ in range(20000))
    else: data = b"".join(rnd.choice([b"\x1b[%d;%d;%du" % (rnd.randrange(2000000), rnd.randrange(300), rnd.randrange(2000000)), b"\x1b[<%d;%d;%dM" % (rnd.randrange(130), rnd.randrange(1000), rnd.randrange(1000)), b"\x1b[%d;%dR" % (rnd.randrange(500), rnd.randrange(500)), b"\x1b[?%du" % rnd.randrange(64), b"\x1b[%d;%dt" % (rnd.randrange(9), rnd.randrange(9999))]) for _ in range(8000))
    h.blast(data); h.pump(1.5)
    exited = not h.alive()
    st = None
    if exited:
        pass
    ok = responsive = None
    if h.alive():
        before = h.screen(); h.t.send(b"\x1bOP", 0, h._on); h.pump(1.0); responsive = h.screen() != before
    modes, kb = h.modes()
    on = sorted(k for k, v in modes.items() if v and k != 25)
    log = "".join(open(f, errors="replace").read() for f in glob.glob(h.t.d + "/log/*"))
    pan = "panic" in log.lower()
    print("seed %2d kind %d exited=%s responsive=%s modes_left_on=%s panic_in_log=%s" % (seed, kind, exited, responsive, on if exited else "(running)", pan), flush=True)
    h.close()
stop()
