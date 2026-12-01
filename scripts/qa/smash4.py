import sys, random
sys.path.insert(0, "/home/user/HEXE/.claude/worktrees/agent-a22252501133982ef/scripts/qa")
from smash_env import *


def leaks(h):
    r = req_pane(h)
    body = [l for l in r.split("\n")[3:] if l.startswith(("┃", "│"))]
    return sum(l.count("<") + l.count(">") for l in body)


def fresh(kbd=True):
    h = start(kbd=kbd)
    to_recast(h)
    for i in range(4):
        h.send(b"\x1b[15~", 0.7)
        h.send(b"\x1b[B" * 5 + b"X-T%d: 1" % i, 0.2)
    h.send(b"\x1b[15~", 0.7)
    return h


def run(name, gen, kbd=True, settle=1.5):
    h = fresh(kbd)
    base = leaks(h)
    gen(h)
    h.pump(settle)
    print("%-28s leaks=%d (base %d) alive=%s" % (name, leaks(h) - base, base, h.alive()))
    h.close()


random.seed(1)
# a) single chords one write each, rapid
def a(h):
    for i in range(300):
        h.t.send(random.choice([K_PREV, K_NEXT]), 0, h._on)
        time.sleep(0.002)
# b) big bursts in a single write
def b(h):
    h.send(b"".join(random.choice([K_PREV, K_NEXT, K_PREV2, K_NEXT2]) for _ in range(1500)), 0.5)
# c) split sequences at every boundary
def c(h):
    for i in range(200):
        s = random.choice([K_PREV, K_NEXT])
        k = random.randint(1, len(s) - 1)
        h.t.send(s[:k], 0, h._on)
        time.sleep(random.choice([0, 0.001, 0.02, 0.06]))
        h.t.send(s[k:], 0, h._on)
        time.sleep(0.002)
# d) alt+shift forms and ESC-prefixed legacy
def d(h):
    h.send(b"".join(random.choice([A_PREV, A_NEXT, b"\x1b[1;4D", b"\x1b[1;3C"]) for _ in range(800)), 0.5)
# e) interleave kitty w/ legacy ESC <
def e(h):
    for i in range(300):
        h.t.send(random.choice([K_PREV, K_NEXT, A_PREV, A_NEXT]), 0, h._on)
        time.sleep(0.001)
# f) split with an ESC timeout gap: lone ESC then the rest '[44:60;6u'
def f(h):
    for i in range(100):
        h.t.send(b"\x1b", 0, h._on)
        time.sleep(random.choice([0.0, 0.01, 0.05, 0.2]))
        h.t.send(random.choice([K_PREV, K_NEXT])[1:], 0, h._on)
        time.sleep(0.01)

for nm, g in (("a rapid singles", a), ("b 1500 burst", b), ("c split anywhere", c), ("d alt forms", d), ("e mixed", e), ("f ESC then rest", f)):
    run(nm, g)
stop()
