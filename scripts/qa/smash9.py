import sys, random
sys.path.insert(0, "/home/user/HEXE/.claude/worktrees/agent-a22252501133982ef/scripts/qa")
from smash4_lib import *
import importlib.util

random.seed(11)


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

U = b"\x1a"  # ctrl+z? (undo is ctrl+z in editor?) -- also try kitty forms
CU = b"\x1b[122;5u"; CY = b"\x1b[121;5u"; CZS = b"\x1b[122;6u"; CA = b"\x1b[97;5u"

# 4. editor
h = run("hold-repeat typing 20000", lambda h: h.blast(b"A" * 20000)); h.close()
h = run("massive paste 8MB single line", lambda h: h.blast(b"\x1b[200~" + b"B" * 8_000_000 + b"\x1b[201~", deadline=200)); h.pump(5); print("  resp after:", responsive(h)); h.close()
h = run("massive paste 4MB many lines", lambda h: h.blast(b"\x1b[200~" + (b"line of text\r\n" * 300000) + b"\x1b[201~", deadline=200)); h.pump(5); print("  resp after:", responsive(h)); h.close()
h = run("undo/redo spam", lambda h: h.blast((b"abc" + CU * 3 + CY * 2 + CZS * 3 + b"\x1a\x19") * 2000)); h.close()
h = run("select-all+delete spam", lambda h: h.blast((b"hello world" + CA + b"\x7f" + CU + CA + b"\x1b[3~") * 1500)); h.close()
h = run("cursor spam at edges", lambda h: h.blast(b"".join(random.choice([b"\x1b[A", b"\x1b[B", b"\x1b[C", b"\x1b[D", b"\x1b[H", b"\x1b[F", b"\x1b[5~", b"\x1b[6~", b"\x1b[1;5H", b"\x1b[1;5F", b"\x1b[1;2A", b"\x1b[1;6C"]) for _ in range(30000)))); h.close()
h = run("binary body / nul in editor", lambda h: h.blast(b"\x1b[200~" + bytes(random.randrange(256) for _ in range(200000)) + b"\x1b[201~")); h.close()
h = run("UTF-16 paste", lambda h: h.blast(b"\x1b[200~" + "héllo wörld ☃ 𝄞".encode("utf-16") * 5000 + b"\x1b[201~")); h.close()
h = run("wide/bidi/zwj paste", lambda h: h.blast(b"\x1b[200~" + "‮​́👨‍👩‍👧‍👦世界ﷺ".encode() * 3000 + b"\x1b[201~")); h.close()

# 5. nav/dialog spam
def nav(h):
    keys = [b"\x1b.", b"\x1b,", b"\x1b[46;5u", b"\x1b[44;5u", b"\x1b[6;5~", b"\x1b[5;5~", K_NEXT, K_PREV]
    h.blast(b"".join(random.choice(keys) for _ in range(6000)))
h = run("rapid tab switching", nav); h.close()
def pal(h):
    h.blast((b"\x1b[112;6u" + b"\x1b" + b"?" + b"\x1b" + b"\x10" + b"zzz" + b"\x1b\x1b") * 800)
h = run("palette/help open-close spam", pal); h.close()
def quitspam(h):
    h.blast(b"\x11\x1b\x11\x1b[B\x1b[C\x1b[D\r\x1b" * 300)  # ctrl+q, esc ... ends with maybe quit
h = run("quit dialog spam (enter may quit)", quitspam); h.close()
def quit_mash(h):
    h.blast(b"\x11" + b"".join(random.choice([b"\t", b"\x1b[C", b"\x1b[D", b"n", b"\x1b", b"x"]) for _ in range(3000)))
h = run("quit dialog mash no-enter", quit_mash); h.close()
def confirm(h):   # confirm dialog: close recast tab with unsent edits
    h.blast(b"edit" + b"\x17" + b"".join(random.choice([b"\t", b"\x1b[C", b"\x1b[D", b"x", b"\x7f", b" "]) for _ in range(3000)))
h = run("confirm dialog mash", confirm); h.close()
def ctxmenu(h):
    h.blast((b"\x1b[21;2~" + b"\x1b[B\x1b[B" + b"\x1b") * 1500 + (b"\x1bm" + b"\x1b[A" + b"\x1b") * 1500)
h = run("context menu spam", ctxmenu); h.close()

# 6. mouse smash
def ms(h):
    ev = []
    for _ in range(8000):
        x, y = random.randint(0, 130), random.randint(0, 45)   # also outside
        k = random.choice(["click", "dbl", "trip", "drag", "wheel", "right", "mid", "move", "edge"])
        if k == "click": ev.append(click(x, y))
        elif k == "dbl": ev.append(click(x, y) * 2)
        elif k == "trip": ev.append(click(x, y) * 3)
        elif k == "drag": ev.append(mouse(0, x, y) + mouse(32, x + 5, y + 2) + mouse(32, random.randint(0, 130), random.randint(0, 45)) + mouse(0, x + 9, y, True))
        elif k == "wheel": ev.append(mouse(random.choice([64, 65, 66, 67, 68, 69]), x, y) * random.randint(1, 10))
        elif k == "right": ev.append(click(x, y, 2))
        elif k == "mid": ev.append(click(x, y, 1))
        elif k == "move": ev.append(mouse(35, x, y))
        else: ev.append(click(random.choice([0, 1, 119, 120, 121, 500, 99999]), random.choice([0, 1, 39, 40, 41, 500, 99999])))
    h.blast(b"".join(ev))
h = run("mouse smash (recast)", ms); h.close()
h = run("mouse smash (proxy)", ms, rec=False); h.close()
def ms2(h):
    h.blast(b"".join([mouse(0, 1, 1), mouse(0, 1, 1, True)] * 3000))
h = run("click top-left x6000", ms2); h.close()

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
