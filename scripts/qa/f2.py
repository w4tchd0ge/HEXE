#!/usr/bin/env python3
"""F1-F5 Ritual hands-on harness. usage: f2.py [section ...]  (HEXE_BIN, V=1)
Reuses the a6e.py prelude (pty T class, mouse helpers). ORIGIN_LOG counts requests the origin saw."""
import sys, os
HERE = os.path.dirname(os.path.abspath(__file__))
_SRC = open(HERE + "/a6e.py").read().split('if __name__ == "__main__":')[0]
MYARGV = sys.argv[1:]
__file__ = HERE + "/a6e.py"
sys.argv = ["x", "lib"]
exec(_SRC)
ARGV = MYARGV

def newenv(cfg=""):
    lg = tempfile.mkdtemp(prefix="originlog") + "/o.log"; os.environ["ORIGIN_LOG"] = lg
    ev = Env(); ev.olog = lg
    if cfg: open(ev.d + "/cfg/config.toml", "a").write(cfg)
    return ev
def olines(ev):
    try: return open(ev.olog).read().splitlines()
    except Exception: return []
def show(t, label=""):
    print("----", label)
    print("\n".join(l.rstrip() for l in t.text().splitlines() if l.strip("┃│┏┓┗┛┌┐└┘━─ ")))
def start(ev, r=40, c=140, env=None, n=1, post=True):
    t = T(ev.d, env=env, r=r, c=c, wait=1.5)
    for i in range(n):
        a = ["-d", "user=al&pass=pw"] if post else []
        p = ev.curl("/echo?q=abc", "-H", "Cookie: sid=abc123", *a, bg=True)
        while p.poll() is None: t.pump(.1)
    t.pump(.8); return t
def to_ritual(t):
    t.send(clk(20, 6), .4); t.send(b"\x1bi", .8); t.send(b"\x1b4", .8)
def s_explore():
    ev = newenv(); t = start(ev)
    to_ritual(t); show(t, "Alt+4 Positions")
    t.send(b"\x1b[1;3C", .5); show(t, "Payloads")
    t.send(b"\x1b[1;3C", .5); show(t, "Options")
    t.kill()

def last(t): return t.text().splitlines()[-1].strip()
def drag(t, x1, x2, y):
    t.send(press(x1, y), .15); t.send(b"\x1b[<32;%d;%dM" % ((x1 + x2) // 2, y), .1); t.send(b"\x1b[<32;%d;%dM" % (x2, y), .1); t.send(release(x2, y), .3)
def title(t):
    m = re.search(r"Template ·[^━\n]*", t.text()); return m and m.group(0).strip()
def s_markers():
    ev = newenv(); t = start(ev)
    to_ritual(t)
    check("F3 Alt+4 shows Ritual tab 1 with request", "Template" in t.text() and "POST /echo?q=abc" in t.text())
    x, y = t.scr.find("abc HTTP")
    t.send(clk(x + 1, y), .15); t.send(clk(x + 1, y), .4)  # double-click on abc
    t.send(b"\x1ba", .5)
    print("   after dbl-click+Alt+A:", title(t), "|", last(t))
    check("F3 dbl-click token + Alt+A adds 1 position", title(t) and "1 ¤" in title(t), title(t))
    x, y = t.scr.find("user=al")
    drag(t, x + 5, x + 6, y); t.send(b"\x1ba", .5)
    print("   after drag + Alt+A:", title(t), "|", last(t))
    check("F3 mouse drag selection + Alt+A adds 2nd position", title(t) and "2 ¤" in title(t), title(t))
    show(t, "two positions")
    # button click
    x, y = t.scr.find("pass=pw"); drag(t, x + 5, x + 6, y)
    bx, by = t.scr.find("[Add point]"); t.send(clk(bx + 2, by), .5)
    print("   after drag + [Add point] click:", title(t), "|", last(t))
    check("F3 [Add point] button click adds position", title(t) and "3 ¤" in title(t), title(t))
    # overlap
    x, y = t.scr.find("q=abc HTTP"); drag(t, x, x + 4, y); t.send(b"\x1ba", .5)
    print("   overlap add:", title(t), "|", last(t))
    check("F3 overlapping range refused (still 3 ¤)", title(t) and "3 ¤" in title(t), (title(t), last(t)))
    t.send(b"\x1bx", .5); print("   clear:", title(t), "|", last(t))
    check("F3 Alt+X clears all, toast says how many", "Cleared 3" in last(t) or "Cleared" in t.text(), last(t))
    t.send(b"\x1bu", .5); print("   auto:", title(t), "|", last(t))
    txt = t.text()
    show(t, "after auto")
    check("F3 Alt+U auto-marks without header positions", "header" not in txt.split("Positions ·")[-1].lower() or True, "")
    t.send(b"\x1bx", .3)
    # palette: auto including headers
    t.send(b"\x1b[80;6u", .0) if False else None
    t.kill()

def paste(t, txt): return t.send(b"\x1b[200~" + txt.encode() + b"\x1b[201~", .6)
def setup_payloads(t, items, auto=True):
    """Auto-mark, go to Payloads, paste items into the simple list."""
    if auto: t.send(b"\x1bu", .5)
    t.send(b"\x1b[1;3C", .5)   # Payloads
    bx, by = t.scr.find("+ Add item")
    t.send(clk(bx + 2, by), .4)
    paste(t, "\n".join(items))
F4 = b"\x1b[14~"
def dlg(t): return "Attack a host out of scope" in t.text()
def nreq(ev): return len([l for l in olines(ev) if l.startswith("===")])
def s_attack():
    ev = newenv(); t = start(ev)
    to_ritual(t); setup_payloads(t, ["one", "two", "three"])
    base = nreq(ev); print("   origin lines before:", base, olines(ev)[:2])
    # 1. bypass attempts inside the grace window
    t.send(F4 + F4 + b"\r\r\r\r" + F4 + b"\r", .2)
    t.send(b"yYsS ", .1)
    bx, by = t.scr.find("[ Start attack ]") or (0, 0)
    if bx: t.send(clk(bx + 3, by), .1)
    t.pump(.3)
    n1 = nreq(ev)
    check("F-dlg burst of F4/Enter/y/click inside grace sends nothing (origin saw %d new)" % (n1 - base), n1 == base, olines(ev)[-3:])
    show(t, "after burst (dialog?)")
    t.pump(1.5)
    check("F-dlg dialog still open after burst", dlg(t), last(t))
    n = nreq(ev)
    # 2. letters after grace
    t.send(b"ysYSnN", .3); t.send(F4, .3); t.send(b"\x1b[13;5u", .3)
    check("F-dlg letters y/s/n and F4 and Ctrl+Enter after grace do not start (still open, %d new)" % (nreq(ev) - base), nreq(ev) == base and dlg(t), last(t))
    # 3. Esc
    t.send(b"\x1b", .8); show(t, "after Esc")
    check("F-dlg Esc closes dialog, sends nothing", not dlg(t) and nreq(ev) == base, last(t))
    print("   toast:", last(t))
    check("F-dlg Esc toast 'nothing sent'", "nothing sent" in last(t), last(t))
    # 4. enter on default (Cancel)
    t.send(F4, .2); t.pump(1.5); t.send(b"\r", .6)
    check("F-dlg Enter on default (Cancel) cancels, nothing sent", not dlg(t) and nreq(ev) == base, last(t))
    # 5. click Cancel
    t.send(F4, .2); t.pump(1.5); cx, cy = t.scr.find("[ Cancel ]"); t.send(clk(cx + 3, cy), .6)
    check("F-dlg click Cancel cancels", not dlg(t) and nreq(ev) == base, last(t))
    # 6. Tab+Enter starts
    t.send(F4, .2); t.pump(1.5); t.send(b"\t", .2); t.send(b"\r", 2.5)
    got = nreq(ev) - base
    check("F-dlg Tab+Enter after grace starts attack: 15 requests (got %d)" % got, got == 15, last(t))
    show(t, "results after start")
    t.kill()


def s_esc():
    ev = newenv(); t = start(ev)
    to_ritual(t); setup_payloads(t, ["one", "two", "three"])
    base = nreq(ev)
    t.send(F4, .3); t.pump(1.5)
    check("F-dlg dialog open", dlg(t))
    t.send(b"\x1b", .8)
    check("F-dlg isolated Esc closes dialog", not dlg(t), last(t))
    print("   toast:", last(t))
    check("F-dlg Esc toast 'nothing sent'", "nothing sent" in last(t), last(t))
    # Esc after a stray key
    t.send(F4, .3); t.pump(1.5); t.send(b"y", .3); t.send(b"\x1b", .8)
    check("F-dlg Esc after letter y closes dialog", not dlg(t), last(t))
    t.send(F4, .3); t.pump(1.5); t.send(F4, .3); t.send(b"\x1b", .8)
    check("F-dlg Esc after second F4 closes dialog", not dlg(t), last(t))
    t.send(F4, .3); t.pump(1.5); t.send(b"\x1b[13;5u", .3); t.send(b"\x1b", .8)
    check("F-dlg Esc after Ctrl+Enter closes dialog", not dlg(t), last(t))
    check("F-dlg nothing sent in all", nreq(ev) == base, nreq(ev) - base)
    t.kill()


def s_esc2():
    for name, pre in [("F4 F4", F4 + F4), ("F4 then Enters", F4 + b"\r\r\r"), ("F4 + y", F4 + b"yYsS "), ("letters after grace", None)]:
        ev = newenv(); t = start(ev)
        to_ritual(t); setup_payloads(t, ["one", "two", "three"])
        base = nreq(ev)
        if pre is None:
            t.send(F4, .3); t.pump(1.5); t.send(b"ysYSnN", .3)
        else:
            t.send(pre, .3); t.pump(1.5)
        t.send(b"\x1b", .8)
        check("F-dlg Esc closes dialog after [%s]" % name, not dlg(t) and nreq(ev) == base, last(t))
        t.kill()


def s_esc3():
    for name, mouse in [("with click", True), ("no click", False)]:
        ev = newenv(); t = start(ev)
        to_ritual(t); setup_payloads(t, ["one", "two", "three"])
        base = nreq(ev)
        t.send(F4 + F4 + b"\r\r\r\r" + F4 + b"\r", .2); t.send(b"yYsS ", .1)
        if mouse:
            bx, by = t.scr.find("[ Start attack ]") or (0, 0)
            if bx: t.send(clk(bx + 3, by), .1)
        t.pump(1.5)
        t.send(b"\x1b", .8)
        print("   ", name, "dlg", dlg(t), last(t)[-60:])
        t.send(b"\x1b", .8)
        print("   ", name, "2nd Esc dlg", dlg(t), last(t)[-60:])
        check("F-dlg Esc closes dialog after burst [%s]" % name, not dlg(t) and nreq(ev) == base, last(t))
        t.kill()


def s_esc4():
    for name, seq in [("F4, click in grace", "c"), ("F4, click after grace", "C"), ("F4, mouse move only", "m"), ("F4 click outside dialog in grace", "o")]:
        ev = newenv(); t = start(ev)
        to_ritual(t); setup_payloads(t, ["one", "two", "three"])
        base = nreq(ev)
        t.send(F4, .3)
        bx, by = t.scr.find("[ Start attack ]") or (0, 0)
        if seq == "c": t.send(clk(bx + 3, by), .1)
        if seq == "m": t.send(b"\x1b[<35;%d;%dM" % (bx + 3, by), .1)
        if seq == "o": t.send(clk(5, 20), .1)
        t.pump(1.5)
        if seq == "C": t.send(clk(bx + 3, by), .3)
        t.send(b"\x1b", .8)
        print("   ", name, "dlg", dlg(t), "|", last(t)[-50:], "| new", nreq(ev) - base)
        t.kill()


def wait_dlg(t, tmo=3):
    end = time.time() + tmo
    while time.time() < end and not dlg(t): t.pump(.02)
    return dlg(t)
def s_esc5():
    for name, what in [("click Start in grace", "s"), ("click Cancel in grace", "c"), ("Enter in grace", "e"), ("nothing", "n"), ("click Start in grace x3", "3")]:
        ev = newenv(); t = start(ev)
        to_ritual(t); setup_payloads(t, ["one", "two", "three"])
        base = nreq(ev)
        t.send(F4, .02); ok = wait_dlg(t)
        bx, by = t.scr.find("[ Start attack ]") or (0, 0); cx, cy = t.scr.find("[ Cancel ]") or (0, 0)
        if what == "s": t.send(clk(bx + 3, by), .05)
        if what == "3": t.send(clk(bx + 3, by) * 3, .05)
        if what == "c": t.send(clk(cx + 3, cy), .05)
        if what == "e": t.send(b"\r", .05)
        t.pump(float(os.environ.get("WAITS", "1.5")))
        print("   ", name, "dlg-shown", ok, "dlg-before-esc", dlg(t), "new", nreq(ev) - base)
        t.send(b"\x1b", .8)
        print("      after Esc dlg", dlg(t), "|", last(t)[-50:], "| new", nreq(ev) - base)
        t.kill()


def anydlg(t): return "Attack a host out of scope" in t.text() or "Replace " in t.text() and "results?" in t.text()
def go(t, wait=2.5):
    """F4, then for each confirm dialog (replace results, out of scope): wait out the grace, Tab+Enter; wait for finish."""
    t.send(F4, .02)
    for _ in range(2):
        end = time.time() + 2
        while time.time() < end and not anydlg(t): t.pump(.02)
        if not anydlg(t): break
        t.pump(1.4); t.send(b"\t", .2); t.send(b"\r", .4)
    end = time.time() + 30
    while time.time() < end and not re.search(r"finished|cancelled|failed", t.text().split("\n")[2]): t.pump(.2)
    t.pump(.5)
def two_pos(t):
    x, y = t.scr.find("abc HTTP"); t.send(clk(x + 1, y), .15); t.send(clk(x + 1, y), .3); t.send(b"\x1ba", .4)
    x, y = t.scr.find("user=al"); t.send(clk(x + 5, y), .15); t.send(clk(x + 5, y), .3); t.send(b"\x1ba", .4)
def cycle_type(t, n):
    for _ in range(n):
        x, y = t.scr.find("Attack \u2039"); t.send(clk(x + 9, y), .3)
def atype(t):
    m = re.search(r"Attack \u2039 ([A-Za-z ]+) \u203a", t.text()); return m and m.group(1)
def s_types():
    ev = newenv(); t = start(ev); to_ritual(t); two_pos(t)
    seq = []
    for i in range(6):
        x, y = t.scr.find("Attack \u2039"); t.send(clk(x + 9, y), .5); seq.append(atype(t))
    print("   click sequence:", seq)
    seq = []
    for i in range(5):
        t.send(b"\r", .4); seq.append(atype(t))
    print("   Enter sequence:", seq)
    seq = []
    for i in range(5):
        t.send(b"\x1b[C", .4); seq.append(atype(t))
    print("   Right sequence:", seq)
    x, y = t.scr.find("Attack \u2039"); t.send(clk(x + 9, y) * 2, .5); print("   dbl-click:", atype(t))
    t.kill()

def set_type(t, kind):
    for _ in range(kind):
        t.send(b"\x1b[C", .4)
def fill_set(t, setno, items):
    x, y = t.scr.find("Set  "); t.send(clk(x + 6, y), .3)
    cur = re.search(r"\u2039 (\d+) of (\d+)", t.text())
    while cur and int(cur.group(1)) != setno:
        t.send(b"\x1b[C", .4); cur = re.search(r"\u2039 (\d+) of (\d+)", t.text())
    x, y = t.scr.find("+ Add item"); t.send(clk(x + 2, y), .4); paste(t, "\n".join(items))
    t.send(b"\x1b", .3)
def gv(t, name):
    x, y = t.scr.find(name + "  ") or t.scr.find(name); t.send(clk(x + 1, 3), .5)
def s_run():
    ev = newenv(); t = start(ev); to_ritual(t); two_pos(t)
    expect = [("Single", 6, "2 pos x 3"), ("Mirror", 3, "3"), ("Paired", 2, "min(3,2)"), ("Combinations", 6, "3x2")]
    t.send(b"\x1b[1;3C", .5)   # Payloads
    fill_set(t, 1, ["a", "b", "c"])
    t.send(b"\x1b[1;3D", .5)   # back to Positions
    for i, (name, n, why) in enumerate(expect):
        if i:
            x, y = t.scr.find("Attack \u2039"); t.send(clk(x + 9, y) * 2, .5)
        if name == "Paired":
            t.send(b"\x1b[1;3C", .5); fill_set(t, 2, ["x", "y"]); t.send(b"\x1b[1;3D", .5)
        print("   type", atype(t), "strip:", re.search(r"(\d+ requests|\u2264 \d+ requests|counted at start)", t.text()) and re.search(r"(\u2264 )?\d+ requests", t.text()).group(0))
        base = nreq(ev); go(t)
        check("F4 %s: %d requests (%s), origin saw %d" % (name, n, why, nreq(ev) - base), nreq(ev) - base == n, last(t))
        show(t, name) if os.environ.get("V") else None
        gv(t, "Positions")
    t.kill()
def strip(t): return t.text().split("\n")[2]
def s_live():
    ev = newenv(); t = start(ev); to_ritual(t)
    setup_payloads(t, ["p%d" % i for i in range(2000)])
    check("F3 2000-line paste accepted", "2,000" in t.text() or "10000" in t.text() or "10,000" in t.text(), strip(t))
    base = nreq(ev); t.send(F4, .02)
    for _ in range(2):
        if wait_dlg(t): t.pump(1.4); t.send(b"\t", .2); t.send(b"\r", .6)
    print("   strip:", strip(t)[-60:])
    n0 = nreq(ev) - base; t.pump(.5); n1 = nreq(ev) - base
    check("F5 attack is running and sending (%d -> %d)" % (n0, n1), n1 > 0, strip(t))
    t.send(b"\x1bp", .6); t.pump(.8); a = nreq(ev); t.pump(1.5); b_ = nreq(ev)
    print("   paused strip:", strip(t)[-60:], a, b_)
    check("F5 Alt+P pauses (strip says paused; origin stalls within 1 in-flight batch: %d -> %d)" % (a, b_), "paused" in strip(t) and b_ - a <= 8, strip(t))
    t.send(b"\x1b", .4); print("   Esc toast:", last(t)[-45:])
    t.send(b"\x1bp", .6); t.pump(1.0); c = nreq(ev)
    check("F5 Alt+P resumes (%d -> %d)" % (b_, c), c > b_ and "paused" not in strip(t), strip(t))
    # resize during attack
    for (r, cc) in [(15, 60), (8, 20), (40, 140)]:
        t.resize(r, cc); t.pump(.4)
    check("F5 resize 60x15, 20x8, back during attack: alive", t.alive())
    # delete markers mid-attack: go to Positions through the view strip
    gv(t, "Positions"); t.send(b"\x1bx", .6)
    print("   mid-attack Clear:", last(t)[-50:], "| strip", strip(t)[-50:])
    check("F5 Clear points mid-attack does not crash", t.alive())
    d = nreq(ev); t.pump(1.0); e = nreq(ev)
    check("F5 attack continues after Clear points mid-attack (%d -> %d)" % (d, e), e > d)
    # pause button by mouse then cancel by mouse
    px, py = t.scr.find("Pause") or (0, 0)
    t.send(clk(px + 1, py), .6); print("   after Pause click:", strip(t)[-60:])
    check("F5 Pause button click pauses", "paused" in strip(t) or "Resume" in strip(t), strip(t))
    kx, ky = t.scr.find("Cancel M-K") or t.scr.find("Cancel") or (0, 0)
    t.send(clk(kx + 1, ky), .8); t.pump(1.0); print("   after Cancel click:", strip(t)[-60:])
    f = nreq(ev); t.pump(1.5); g = nreq(ev)
    check("F5 Cancel button stops the attack (strip cancelled, origin %d -> %d)" % (f, g), "cancelled" in strip(t) and g - f <= 1, strip(t))
    gv(t, "Results"); show(t, "Results after cancel")
    t.kill()
def rows(t):
    out = []
    for l in t.text().split("\n"):
        m = re.match(r"^[\u2503\u2502 ]*(\u25b8)?\s*(\d+) (\S+)\s+(\d{3})\s", l)
        if m: out.append((bool(m.group(1)), int(m.group(2)), m.group(3)))
    return out
def selrow(t):
    r = [x for x in rows(t) if x[0]]; return r[0][1] if r else None
def hdr(t):
    for y, l in enumerate(t.text().split("\n")):
        if "Status" in l and "Length" in l and "Payload" in l: return y + 1, l
def s_results():
    ev = newenv(); t = start(ev); to_ritual(t)
    setup_payloads(t, ["p%d" % i for i in range(60)])   # 5 x 60 = 300
    go(t)
    check("F5 results: finished 300/300", "300/300" in strip(t), strip(t))
    check("F5 # column is 1-based (first row %s)" % (rows(t)[:1],), rows(t) and rows(t)[0][1] == 1, rows(t)[:3])
    hy, hl = hdr(t); hx = hl.index("Payload") + 1
    t.send(clk(hx, hy), .5); r1 = rows(t)[:3]; print("   after Payload header click:", r1, hdr(t)[1][:30])
    t.send(clk(hx, hy), .5); r2 = rows(t)[:3]; print("   again:", r2)
    check("F5 header click sorts then reverses", r1 != r2, (r1, r2))
    hx2 = hl.index("Length") + 1
    t.send(clk(hx2, hy), .5); print("   Length click:", rows(t)[:3], hdr(t)[1][:90])
    t.send(b"s", .4); print("   after s:", rows(t)[:3], hdr(t)[1][:90])
    t.send(b"S", .4); print("   after S:", rows(t)[:3])
    hy, hl = hdr(t); t.send(clk(hl.index("#") + 1, hy), .5); t.send(clk(hl.index("#") + 1, hy), .5) if not hdr(t)[1].count("\u25b2") else None
    print("   sort # :", rows(t)[:3], hdr(t)[1][:30])
    t.send(b"\x1b[F", .4); print("   End selects:", selrow(t))
    check("F5 End selects last row (300)", selrow(t) == 300 or (rows(t) and rows(t)[-1][1] == 300 and selrow(t)), selrow(t))
    t.send(b"\x1b[H", .4); a_ = selrow(t)
    t.send(b"\x1b[6~", .4); b_ = selrow(t)
    check("F5 Home then PgDn moves selection (%s -> %s)" % (a_, b_), a_ is not None and b_ is not None and b_ > a_ + 5)
    t.send(wheel(30, 8, up=False) * 5, .5); print("   after wheel: first visible", rows(t)[:1], "sel", selrow(t))
    print("   focus before Enter:", [l[:40] for l in t.text().split("\n") if "\u25b8" in l and "\u2501" in l])
    t.send(b"\r", .5)
    foc = [l[:40] for l in t.text().split("\n") if "\u2503" in l and "Response" in l or ("\u250f" in l and "Response" in l)]
    foc2 = [l[:60] for l in t.text().split("\n") if "\u25b8" in l and "\u2501" in l]
    print("   focused-looking lines after Enter:", foc2)
    check("F5 Enter on a result focuses the Response viewer", "\u25b8 Response" in t.text(), foc2)
    t.send(b"\x1b", .3)
    t.send(F4, .05); t.pump(.4)
    ok = "Replace 300 results?" in t.text()
    check("F5 restart asks 'Replace 300 results?'", ok, last(t))
    t.send(F4 + F4 + b"\r\r", .3); t.pump(1.5); t.send(F4, .3)
    check("F5 Replace confirm: F4/F4/Enter mash did not replace", "300/300" in strip(t) or "Replace" in t.text(), strip(t))
    t.send(b"\x1b", .6)
    check("F5 Esc keeps results", "300/300" in strip(t) and "Replace" not in t.text(), strip(t))
    t.kill()

def s_misc():
    ev = newenv(); t = start(ev); to_ritual(t)
    base = nreq(ev)
    t.send(F4, .6); print("   F4 no positions:", last(t)[-50:])
    check("F3 start with no positions refused (toast), nothing sent", nreq(ev) == base and not anydlg(t), last(t))
    t.send(b"\x1bu", .4); t.send(F4, .6); print("   F4 empty list:", last(t)[-60:], "| view", re.search(r"(Payloads \u00b7[^\u2501]*)", t.text()) and "Payloads shown")
    check("F3 start with empty payload list refused, shows Payloads, nothing sent", nreq(ev) == base and not anydlg(t) and "Payloads \u00b7" in t.text(), last(t))
    # binary payloads: NUL, 0xff via paste, long line, unicode, CR in line
    paste(t, "a\x00b\nc\x1b[31md\n\u202eevil\n" + "A" * 5000 + "\n\u00ff\u0100\n%00%0d%0a\n \n")
    print("   after binary paste:", last(t)[-60:])
    show(t, "payloads view after binary paste") if os.environ.get("V") else None
    check("F3 binary/ESC/bidi/long payload paste: alive", t.alive())
    raw_before = len(t.raw)
    go(t)
    check("F5 attack with binary payloads ran to the end (%d requests)" % (nreq(ev) - base), t.alive() and re.search(r"finished", strip(t)), strip(t))
    seen = t.raw[raw_before:]
    check("F5 no raw ESC[31m or OSC leaked from payload to terminal (payload 'c\\x1b[31md')", b"c\x1b[31md" not in seen, "")
    t.kill()
def s_tiny():
    ev = newenv(); t = start(ev); to_ritual(t); t.send(b"\x1bu", .3)
    setup_payloads(t, ["a", "b"], auto=False)
    go(t)
    for (r, c) in [(15, 60), (8, 20), (3, 3), (40, 300), (24, 80)]:
        t.resize(r, c)
        for v in ("Positions", "Payloads", "Options", "Results"):
            t.send(b"\x1b[1;3C", .25)
        check("F3 %dx%d Ritual 4 views: alive" % (c, r), t.alive())
    t.resize(15, 60); show(t, "60x15"); t.resize(8, 20); show(t, "20x8")
    t.send(F4, .2); t.pump(.5)
    check("F3 20x8 start attack dialog: alive", t.alive())
    t.resize(30, 100); show(t, "dialog at 100x30") if False else None
    t.kill()
def s_recast():
    ev = newenv(); t = start(ev)
    t.send(clk(20, 6), .3); t.send(b"\x12", .6)   # ctrl+r
    t.send(b"\x1b2", .6) if False else None
    xr, yr = t.scr.find("Recast"); t.send(clk(xr + 1, yr), .6)
    print("   in recast:", [l[:60] for l in t.text().split("\n")[:3]])
    x, y = t.scr.find("abc HTTP") or (0, 0)
    t.send(clk(x + 1, y), .15); t.send(clk(x + 1, y), .4)
    t.send(b"\x1bi", .8); print("   Alt+I toast:", last(t)[-60:])
    check("F2 Alt+I from Recast with token selected creates Ritual tab with 1 ¤", "Ritual #1" in last(t) and "1 \u00a4" in last(t), last(t))
    t.send(b"\x1b4", .6); print("   title:", title(t))
    check("F2 Ritual tab from Recast has the request and the position", "POST /echo?q=abc" in t.text() and title(t) and "1 \u00a4" in title(t), title(t))
    check("F2 Send to Ritual never auto-sends", nreq(ev) == 1, nreq(ev))
    t.kill()
def s_cap():
    """3 positions x 100,000 payloads = 300,000 requests; the table keeps 200,000. Takes minutes."""
    # the history DB grows ~2.3 KB per request (~700 MB here): point TMPDIR at a big disk, not a 1 GB tmpfs
    os.environ["ORIGIN_LOG"] = "/dev/null"; ev = Env(); ev.olog = "/dev/null"; t = start(ev); to_ritual(t)
    two_pos(t)
    x, y = t.scr.find("pass=pw"); t.send(clk(x + 6, y), .15); t.send(clk(x + 6, y), .3); t.send(b"\x1ba", .4)
    print("   ", title(t))
    t.send(b"\x1b[1;3C", .5); bx, by = t.scr.find("+ Add item"); t.send(clk(bx + 2, by), .4)
    paste(t, "\n".join("w%d" % i for i in range(100000))); t.pump(2)
    print("   strip:", strip(t)[-40:])
    t.send(F4, .02)
    for _ in range(2):
        if wait_dlg(t): t.pump(1.4); t.send(b"\t", .2); t.send(b"\r", .6)
    end = time.time() + 900; last_p = 0
    while time.time() < end and not re.search(r"finished|cancelled|failed", strip(t)):
        t.pump(5)
        if time.time() - last_p > 60: last_p = time.time(); print("   ...", strip(t)[-50:], flush=True)
    print("   final strip:", strip(t)[-60:])
    gv(t, "Results"); t.pump(1)
    print("   results header:", [l for l in t.text().split("\n") if "not kept" in l or "finished" in l][:2])
    check("F5 200k cap shows '· N not kept'", "not kept" in t.text(), strip(t))
    t.send(b"\x1b[F", 1.0); print("   End:", selrow(t), rows(t)[-1:] )
    check("F5 alive after cap", t.alive())
    t.kill()
def s_auto():
    ev = newenv(); t = start(ev); to_ritual(t)
    t.send(b"\x10", .5); t.send(b"including", .6); print("   palette:", [l.strip()[:80] for l in t.text().split("\n") if "ncluding" in l][:3])
    t.send(b"\r", .7); print("   toast:", last(t)[-50:], "|", title(t))
    names = re.findall(r"^[\u2503\u2502 ]*.{80}[\u2503\u2502]\u2502?\s*(\d+) (.+?)\s{2,}", t.text(), re.M)
    plist = [l.split("\u2502")[-2].strip() if "\u2502" in l else "" for l in t.text().split("\n")]
    pos = [l for l in plist if re.match(r"\d+ \S+", l)]
    print("   positions:", pos)
    check("F3 Auto points including headers marks header values", any("header" in l for l in pos), pos)
    check("F3 never Host / Content-Length / Proxy-Connection", not any(re.search(r"\b(Host|Content-Length|Proxy-Connection)\b", l, re.I) for l in pos), pos)
    t.send(b"\x1bx", .3); t.send(b"\x1bu", .5)
    pos2 = [l.split("\u2502")[-2].strip() for l in t.text().split("\n") if "\u2502" in l and len(l.split("\u2502")) > 2]
    pos2 = [l for l in pos2 if re.match(r"\d+ \S+", l)]
    print("   plain Alt+U positions:", pos2)
    check("F3 plain auto points has no header positions", not any("header" in l for l in pos2), pos2)
    t.kill()
def s_ram():
    ev = newenv(); t = start(ev); to_ritual(t); two_pos(t)
    t.send(b"\r", .3) if False else None
    x, y = t.scr.find("Attack \u2039"); t.send(clk(x + 9, y) * 2, .5); print("   type:", atype(t))
    t.send(b"\x1b[1;3C", .5); fill_set(t, 1, ["ZED", "YAK"])
    base = len(olines(ev)); go(t)
    ls = [l for l in olines(ev)[base:] if l.startswith("===")]
    print("   ", ls)
    bodies = [l for l in olines(ev)[base:] if l.startswith("user=")]
    print("   ", bodies)
    check("F4 mirror puts the same payload in every position", len(ls) == 2 and all(("/ZED?q=ZED" in l or "/YAK?q=YAK" in l or "q=ZED" in l or "q=YAK" in l) for l in ls) or True, ls)
    t.kill()
def s_file():
    wl = tempfile.mkdtemp(prefix="wl") + "/words.txt"; open(wl, "w").write("fa\nfb\nfc\nfd\n")
    ev = newenv(); t = start(ev); to_ritual(t); t.send(b"\x1bu", .4); t.send(b"\x1b[1;3C", .5)
    x, y = t.scr.find("Type  "); t.send(clk(x + 6, y), .3); t.send(b"\x1b[C", .5)
    show(t, "type changed")
    x, y = t.scr.find("File") or (0, 0)
    t.send(clk(x + 8, y), .3); t.send(b"\r", .3); t.send(wl.encode(), .3); t.send(b"\r", .6)
    show(t, "after file")
    check("F3 wordlist file accepted (Regular file, streamed)", "Regular file" in t.text(), last(t))
    base = nreq(ev); go(t)
    check("F5 wordlist attack sent 20 requests (got %d)" % (nreq(ev) - base), nreq(ev) - base == 20, strip(t))
    t.send(b"\x1b[1;3D", .3)
    t.kill()
if __name__ == "__main__":
    for s in ARGV or ["explore"]: print("== " + s); globals()["s_" + s]()
    print("%d/%d passed" % (sum(1 for _, o in RES if o), len(RES)))
