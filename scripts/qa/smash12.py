import sys, random
sys.path.insert(0, "/home/user/HEXE/.claude/worktrees/agent-a22252501133982ef/scripts/qa")
from smash4_lib import *
random.seed(5)
def responsive(h, wait=8.0):
    h.send(b"\x1b", 0.3)
    before = h.screen()
    t0 = time.time()
    h.t.send(b"\x1bOP", 0, h._on)
    while time.time() - t0 < wait:
        h.pump(0.1)
        if h.screen() != before:
            h.send(b"\x1b\x1b\x1b", 0.4)
            return "ok(%.1fs)" % (time.time() - t0)
    return "DEAF"


def run(name, fn, rec=True, rows=40, cols=120):
    h = start(rows, cols)
    if rec:
        to_recast(h)
    t0 = time.time()
    try:
        fn(h)
    except Exception as e:
        print("  EXC", repr(e))
    el = time.time() - t0
    h.pump(0.5)
    a = h.alive()
    print("%-34s %5.1fs alive=%s resp=%s" % (name, el, a, responsive(h) if a else "-"), flush=True)
    return h


def mouse(b, x, y, rel=False):
    return b"\x1b[<%d;%d;%d%s" % (b, x, y, b"m" if rel else b"M")


def click(x, y, b=0):
    return mouse(b, x, y) + mouse(b, x, y, True)

# 6b/7. resize
def resz(h):
    sizes = [(8, 20), (1, 1), (2, 2), (15, 60), (40, 120), (80, 300), (3, 200), (200, 3), (24, 80), (5, 5), (0, 0), (1, 300)]
    for _ in range(300):
        r, c = random.choice(sizes)
        h.resize(r, c)
        if random.random() < 0.3:
            h.t.send(random.choice([b"a", b"\x1b[A", K_NEXT, b"?", b"\x1b"]), 0, h._on)
        h.pump(0.01)
    h.resize(40, 120)
    h.pump(1.0)
h = run("resize spam incl 1x1,0x0", resz); h.close()
def resz_pending(h):   # resize while cast + render pending, bigger responses
    for i in range(30):
        h.t.send(b"\x1b[15~", 0, h._on)
        h.resize(random.choice([8, 20, 40]), random.choice([20, 60, 120]))
        h.pump(0.03)
    h.resize(40, 120); h.pump(1.5)
h = run("resize during cast pending", resz_pending); h.close()
def tiny(h):
    for r, c in ((8, 20), (1, 1), (8, 20), (40, 120)):
        h.resize(r, c); h.pump(0.5)
        h.blast(b"\x1b[200~hello\x1b[201~?\x1b\t\r")
h = run("tiny sizes + input", tiny); h.close()
stop()
print("ALL DONE")
