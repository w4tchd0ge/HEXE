import sys, random, signal
sys.path.insert(0, "/home/user/HEXE/.claude/worktrees/agent-a22252501133982ef/scripts/qa")
from smash4_lib import *

random.seed(7)


def responsive(h, wait=8.0):
    """Press F1 and expect the screen to change within `wait` seconds; then Esc x3."""
    h.send(b"\x1b", 0.3)
    before = h.screen()
    t0 = time.time()
    h.t.send(b"\x1bOP", 0, h._on)   # F1
    while time.time() - t0 < wait:
        h.pump(0.1)
        if h.screen() != before:
            lat = time.time() - t0
            h.send(b"\x1b\x1b\x1b", 0.4)
            return "ok(%.1fs)" % lat
    return "DEAF(>%.0fs)" % wait


def restored(h):
    st, kb = h.modes()
    return {k: v for k, v in st.items() if k in (1049, 1000, 1002, 1003, 1006, 2004, 1004, 25)}, kb


def scen(name, fn, fresh_fn=lambda: start(), rec=True):
    h = fresh_fn()
    if rec:
        to_recast(h)
    t0 = time.time()
    try:
        fn(h)
    except Exception as e:
        print("  EXC", e)
    el = time.time() - t0
    h.pump(0.5)
    print("%-34s %5.1fs alive=%s resp=%s" % (name, el, h.alive(), responsive(h) if h.alive() else "-"))
    return h


def flood_keys(n):
    return lambda h: h.blast(b"".join(random.choice([b"a", b"j", b"k", b"\x1b[A", b"\x1b[B", b"\t", b"x", b"\x7f"]) for _ in range(n)))

# 2. floods
for n in (3000, 5000, 20000, 100000):
    h = scen("flood %d keys" % n, flood_keys(n)); h.close()
def kitty_flood(h):
    h.blast(b"".join(random.choice([K_PREV, K_NEXT, b"\x1b[97;5u", b"\x1b[100;6u"]) for _ in range(4000)))
h = scen("flood 4000 kitty csi-u", kitty_flood); h.close()
h = scen("2KiB single write", lambda h: h.blast(b"ab" * 1024)); h.close()
h = scen("flood no-pump (don't read output)", lambda h: h.blast(b"q" * 300000)); h.close()

# TERM=dumb
def dumb_start():
    server()
    h = H(env={"TERM": "dumb"})
    return h
h = scen("TERM=dumb start+flood", flood_keys(4000), fresh_fn=dumb_start, rec=False); print(h.screen()[:300]); h.close()

# 3. malformed
bad = {
    "partial CSI": b"\x1b[" ,
    "partial CSI-u": b"\x1b[44:60;",
    "lone ESC x50": b"\x1b" * 50,
    "high bytes": bytes(random.randrange(128, 256) for _ in range(5000)),
    "random bytes": bytes(random.randrange(256) for _ in range(20000)),
    "NUL x2000": b"\0" * 2000,
    "invalid utf8": b"\xc3\x28\xa0\xa1\xe2\x28\xa1\xf0\x28\x8c\xbc" * 200,
    "paste start no end": b"\x1b[200~" + b"A" * 5000,
    "nested paste starts": b"\x1b[200~\x1b[200~x\x1b[201~\x1b[201~",
    "paste end alone": b"\x1b[201~" * 20,
    "huge CSI params": b"\x1b[" + b"9;" * 50000 + b"m",
    "huge CSI u": b"\x1b[" + b"9;" * 5000 + b"u",
    "OSC unterminated": b"\x1b]52;c;" + b"A" * 100000,
    "DCS unterminated": b"\x1bP" + b"z" * 100000,
    "APC kitty-gfx reply fake": b"\x1b_Gi=1;OK\x1b\\" * 100,
    "SGR mouse garbage": b"\x1b[<99999;99999;99999M\x1b[<0;0;0M\x1b[<-1;5;5M\x1b[<0;1;1;1M" * 100,
    "X10 mouse": b"\x1b[M" + b"\x20\x21\x22" * 50,
    "huge codepoint u": b"\x1b[1114112u\x1b[55296u\x1b[99999999999u\x1b[0u\x1b[57344;99u" * 50,
    "mods overflow": b"\x1b[97;999999999u\x1b[97;0u\x1b[1;65535A",
}
for nm, b in bad.items():
    h = scen(nm, lambda h, b=b: h.blast(b)); h.close()
def huge_paste(h):
    h.t.send(b"\x1b[200~", 0, h._on)
    chunk = b"A" * 65536 + b"\n"
    for _ in range(80):   # ~5 MB
        h.blast(chunk)
    h.t.send(b"\x1b[201~", 0, h._on)
h = scen("5MB bracketed paste", huge_paste); h.pump(10); print("  after wait:", responsive(h)); h.close()
stop()
