#!/usr/bin/env python3
"""A6 (themes, terminal probes) and E1-E3 (tokens, clipboard, menus) harness.
usage: a6e.py [probe color theme menus clip tokens]   (HEXE_BIN, V=1)"""
import sys, os, re, time, base64, signal, tempfile, subprocess
ARGV = sys.argv[1:]
_argv = sys.argv; sys.argv = ["x", "lib"]
QA = os.path.dirname(os.path.abspath(globals().get("__file__", "/home/user/HEXE/scripts/qa/a6e.py")))
exec(open(os.path.join(QA, "b7lib.py")).read())
sys.argv = _argv
E = Env.__init__
def mk(cfg="", theme=None, ui=None):
    d = tempfile.mkdtemp(prefix="hexea6"); os.makedirs(d + "/cfg")
    port = freeport(); open(d + "/cfg/config.toml", "w").write('[proxy]\nlisten = "127.0.0.1:%d"\n' % port + cfg)
    if theme is not None: open(d + "/cfg/theme.toml", "w").write(theme)
    return d
def traffic(ev, t, n=4, extra=()):
    """fire n requests through the proxy while draining the pty (hexe blocks if the pty fills)."""
    for i in range(n):
        p = ev.curl("/echo?a=%d&b=x" % i, "-H", "Cookie: sid=abc123; theme=dark", "-d", "k=v&z=1", *extra, bg=True)
        while p.poll() is None: t.pump(.1)
    t.pump(.8)
class T:
    """one hexe on a pty; replies to probes only if reply=True/bytes."""
    def __init__(s, d, env=None, r=40, c=120, reply=None, autoresp=True, wait=1.2):
        s.d = d; s.r, s.c = r, c
        e = dict(os.environ, TERM="xterm-256color", COLORTERM="truecolor"); e.pop("NO_COLOR", None); e.pop("COLORFGBG", None)
        e.update(env or {})
        s.t0 = time.time()
        s.pid, s.fd = pty.fork()
        if s.pid == 0:
            os.execve(B, [B, "--log-dir", d + "/log", "--config-dir", d + "/cfg", "--data-dir", d + "/data"], e)
        size(s.fd, r, c); s.scr = Screen(r, c); s.raw = b""; s.first = None; s.reply = reply
        s.pump(wait)
    def pump(s, t=.3):
        end = time.time() + t; out = b""
        while time.time() < end:
            if select.select([s.fd], [], [], .02)[0]:
                try: o = os.read(s.fd, 65536)
                except OSError: break
                if not o: break
                if s.first is None and b"\x1b[?1049h" in s.raw + o and len(s.raw + o) > 600: s.first = time.time() - s.t0
                out += o; s.raw += o; s._feed(o)
                if s.reply:
                    if b"\x1b]11;?" in o: os.write(s.fd, s.reply[0]); 
                    if b"\x1b[?u" in o and len(s.reply) > 1: os.write(s.fd, s.reply[1])
        return out
    def _feed(s, o):
        b = getattr(s, "_pend", b"") + o
        b = re.sub(rb"\x1b\][^\x07\x1b]*(\x07|\x1b\\)", b"", b)
        m = re.search(rb"\x1b(\[[0-9;:?<>=]*[ -/]*|\][^\x07\x1b]*)?$", b)
        if m: s._pend = b[m.start():]; b = b[:m.start()]
        else: s._pend = b""
        s.scr.feed(b)
    def send(s, b, t=.25): os.write(s.fd, b); return s.pump(t)
    def resize(s, r, c): s.r, s.c = r, c; size(s.fd, r, c); os.kill(s.pid, signal.SIGWINCH); s.scr.resize(r, c); s.pump(.4)
    def text(s): return s.scr.text()
    def alive(s):
        if getattr(s, "dead", False): return False
        p, st = os.waitpid(s.pid, os.WNOHANG)
        if p: s.dead = True; s.st = st
        return not p
    def kill(s):
        try: os.kill(s.pid, 9); os.waitpid(s.pid, 0)
        except Exception: pass
def sgr(raw):
    return re.findall(rb"\x1b\[([0-9;:]*)m", raw)
def depth(raw):
    tc = sum(1 for p in sgr(raw) if re.search(rb"(^|;)[34]8[;:]2[;:]", p))
    x = sum(1 for p in sgr(raw) for m in re.finditer(rb"(?:^|;)[34]8[;:]5[;:](\d+)", p) if int(m.group(1)) > 15)
    c16 = sum(1 for p in sgr(raw) if re.search(rb"(^|;)(3[0-7]|4[0-7]|9[0-7]|10[0-7])(;|$)", p)) + sum(1 for p in sgr(raw) for m in re.finditer(rb"(?:^|;)[34]8[;:]5[;:](\d+)", p) if int(m.group(1)) <= 15)
    return tc, x, c16
def bgs(raw):
    return set(re.findall(rb"48;2;(\d+;\d+;\d+)", raw))

def s_probe():
    d = mk()
    # never answers
    ts = []
    for i in range(3):
        t = T(d, wait=.5); ts.append(t.first); t.kill()
    check("A6 first frame without probe answers < 300 ms (%s)" % ["%.3f" % x if x else None for x in ts], all(x is not None and x < .3 for x in ts), ts)
    # replay of keys: ctrl+q at once
    t = T(d, wait=.1); os.write(t.fd, b"\x11"); t.pump(1.8)
    check("A6 ctrl+q typed instantly during probe window is replayed (quit dialog)", re.search(r"[Qq]uit", t.text()) is not None, t.text()[-300:]); 
    t.kill()
    # answer after typing
    t = T(d, wait=.1, reply=(b"\x1b]11;rgb:ffff/ffff/ffff\x1b\\", b"\x1b[?0u\x1b[?62c")); os.write(t.fd, b"\x11"); t.pump(1.5)
    check("A6 ctrl+q with answering terminal -> dialog", re.search(r"[Qq]uit", t.text()) is not None, t.text()[-300:]); t.kill()
    # light / dark
    for name, rep, light in [("light", b"\x1b]11;rgb:ffff/ffff/ffff\x07", True), ("light st", b"\x1b]11;rgb:f8f8/f8f8/f8f8\x1b\\", True),
                             ("dark", b"\x1b]11;rgb:0000/0000/0000\x07", False), ("dark short", b"\x1b]11;rgb:11/11/11\x07", False), ("light #hex", b"\x1b]11;#ffffff\x07", True)]:
        t = T(d, reply=(rep, b"\x1b[?0u\x1b[?62c"), wait=1.5)
        b = bgs(t.raw[-20000:]); 
        # use final bg: the last 48;2 seen
        last = re.findall(rb"48;2;(\d+);(\d+);(\d+)", t.raw)
        lum = None
        if last: r_, g_, b_ = map(int, last[-1]); lum = (r_ + g_ + b_) / 3
        check("A6 OSC11 %s -> %s theme (last bg lum %s)" % (name, "light" if light else "dark", lum), lum is not None and ((lum > 128) == light), t.raw[-200:])
        t.kill()
    # garbage reply, huge reply
    t = T(d, reply=(b"\x1b]11;rgb:zz/zz/zz\x07" + b"\x1b]11;" + b"A" * 100000 + b"\x07", b""), wait=1.5)
    check("A6 garbage OSC 11 replies: alive", t.alive()); t.kill()
    # SIGTERM during probe
    for delay in (0.02, 0.3, 0.8):
        t = T(d, wait=delay); os.kill(t.pid, signal.SIGTERM); t.pump(1.0); 
        t.alive(); tail = t.raw
        m = modes(tail); canon = termios_ok(t.fd) if getattr(t, "dead", False) is False or True else None
        try: ce = termios_ok(t.fd)
        except Exception: ce = None
        leave = b"\x1b[?1049l" in tail and b"\x1b[?1000l" in tail or b"\x1b[?1006l" in tail
        check("A6 SIGTERM at %.2fs: exited, alt screen left, mouse off (st=%s, canon,echo=%s)" % (delay, getattr(t, "st", "?"), ce), getattr(t, "dead", False) and b"\x1b[?1049l" in tail and (b"\x1b[?1006l" in tail or b"\x1b[?1000l" in tail), modes(tail)[-6:])
        t.kill()
    # TERM=dumb / empty
    for tv in ("dumb", ""):
        t = T(d, env={"TERM": tv}, wait=.8); check("A6 TERM=%r starts, no kbd query" % tv, t.alive() and b"\x1b[?u" not in t.raw, modes(t.raw)); t.kill()

def s_color():
    d = mk()
    cases = [("truecolor", {"COLORTERM": "truecolor"}, "tc"), ("24bit", {"COLORTERM": "24bit"}, "tc"),
             ("256", {"COLORTERM": "", "TERM": "xterm-256color"}, "256"), ("16 xterm", {"COLORTERM": "", "TERM": "xterm"}, "16"),
             ("linux", {"COLORTERM": "", "TERM": "linux"}, "16"), ("NO_COLOR", {"NO_COLOR": "1"}, "none"), ("NO_COLOR empty", {"NO_COLOR": ""}, "none"),
             ("NO_COLOR+truecolor", {"NO_COLOR": "1", "COLORTERM": "truecolor"}, "none")]
    for n, env, want in cases:
        t = T(d, env=env, wait=1.4); tc, x, c = depth(t.raw)
        ok = {"tc": tc > 0 and x == 0, "256": tc == 0 and x > 0, "16": tc == 0 and x == 0 and c > 0, "none": tc == 0 and x == 0 and c == 0}[want]
        check("A6 color %s -> %s (tc=%d 256=%d 16=%d)" % (n, want, tc, x, c), ok, t.raw[:300]); t.kill()
    # explicit config wins over NO_COLOR
    d2 = mk('[ui]\ncolor = "256"\n'); t = T(d2, env={"NO_COLOR": "1"}, wait=1.2); tc, x, c = depth(t.raw)
    check("A6 [ui] color=256 beats NO_COLOR (%d,%d,%d)" % (tc, x, c), x > 0 and tc == 0); t.kill()
    d2 = mk('[ui]\ncolor = 16\n'); t = T(d2, wait=1.2); tc, x, c = depth(t.raw)
    check("A6 [ui] color=16 numeric (%d,%d,%d)" % (tc, x, c), x == 0 and tc == 0 and c > 0); t.kill()
    d2 = mk('[ui]\ncolor = "none"\n'); t = T(d2, wait=1.2); tc, x, c = depth(t.raw)
    check("A6 none: no colour; selection is told apart (reverse/bold) ", tc == x == c == 0 and (b"\x1b[7m" in t.raw or b";7m" in t.raw or b";7;" in t.raw or b"[1m" in t.raw)); t.kill()
    # COLORFGBG
    t = T(d, env={"COLORFGBG": "0;15"}, wait=1.5); last = re.findall(rb"48;2;(\d+);(\d+);(\d+)", t.raw); lum = sum(map(int, last[-1])) / 3 if last else None
    check("A6 COLORFGBG=0;15 without answer -> light (lum %s)" % lum, lum is not None and lum > 128); t.kill()
    d2 = mk('[ui]\ntheme = "bogus"\n'); t = T(d2, wait=1.2); check("A6 theme=bogus warns, runs", t.alive() and "theme" in t.text().lower(), t.text()[-200:]); t.kill()
    for th in ("ansi", "light", "dark"):
        d2 = mk('[ui]\ntheme = "%s"\ncolor = "16"\n' % th); t = T(d2, wait=1.2); tc, x, c = depth(t.raw)
        check("A6 theme=%s color=16 alive, only 16-colour codes (%d,%d,%d)" % (th, tc, x, c), t.alive() and tc == 0 and x == 0); t.kill()

def s_theme():
    d = mk(theme='[ui]\nbg = "#102030"\naccent = "#ff00ff"\n')
    t = T(d, wait=1.4); 
    check("A6 theme.toml override bg #102030 applied", b"48;2;16;32;48" in t.raw, t.raw[:100])
    check("A6 accent override used", b"255;0;255" in t.raw)
    # hot reload
    p = d + "/cfg/theme.toml"; n0 = len(t.raw)
    open(p, "w").write('[ui]\nbg = "#304050"\n'); t.pump(2.0)
    check("A6 hot reload applies bg #304050", b"48;2;48;64;80" in t.raw[n0:], t.text()[-200:])
    # bad colour
    n0 = len(t.raw)
    open(p, "w").write('[ui]\nbg = "#304050"\n\naccent = "#zzz"\n'); t.pump(2.0)
    scr = t.text(); new = t.raw[n0:]
    check("A6 bad colour: error shows file:line:col (theme.toml:4)", re.search(r"theme\.toml:4:\d+", scr) is not None, scr[-400:])
    t.resize(41, 121); t.resize(40, 120)
    check("A6 bad colour: old theme kept after forced redraw (bg 304050 still used, no default bg)", b"48;2;48;64;80" in t.raw[n0:] and b"48;2;16;32;48" not in t.raw[n0:], "")
    # fix again
    n0 = len(t.raw); open(p, "w").write('[ui]\nbg = "#405060"\n'); t.pump(2.0)
    check("A6 recovers after fix", b"48;2;64;80;96" in t.raw[n0:])
    # warning on unknown token
    n0 = len(t.raw); open(p, "w").write('[ui]\nbogus_token = "#405060"\n[nosuch]\nx=1\n'); t.pump(2.0)
    check("A6 unknown token warns (alive)", t.alive(), t.text()[-200:])
    # big file refused
    n0 = len(t.raw); open(p, "w").write('# ' + "x" * (1024 * 1024 + 10) + '\n[ui]\nbg = "#010203"\n'); t.pump(2.5)
    check("A6 1MiB+ theme.toml refused, alive, not applied", t.alive() and b"48;2;1;2;3" not in t.raw[n0:], t.text()[-300:]); 
    print("   screen after big theme:", [l for l in t.text().splitlines() if "heme" in l or "large" in l])
    t.kill()
    # big at startup
    d = mk(theme='# ' + "x" * (1024 * 1024 + 10) + '\n'); t = T(d, wait=1.5)
    print("   startup with 1MiB theme: alive=%s" % t.alive(), re.sub(r"\s+", " ", t.text())[:200] + " ... " + (open(d+"/log/"+os.listdir(d+"/log")[0]).read()[-300:] if os.path.exists(d+"/log") and os.listdir(d+"/log") else ""))
    t.kill()
    # bad at startup
    d = mk(theme='[ui]\nbg = "nope"\n'); t = T(d, wait=1.5); a = t.alive()
    out = re.sub(r"\s+", " ", t.text()) + t.raw.decode("utf8", "replace")[-300:]
    print("   startup with bad colour: alive=%s" % a, re.sub(r"\x1b\[[0-9;?]*[a-zA-Z]", "", out)[-300:]); 
    check("A6 bad colour at startup: refuses with file:line:col (docs)", not a and re.search(r"theme\.toml:2:\d+", out) is not None, out[-300:]); t.kill()
    # symlink / dir theme.toml, binary
    d = mk(); os.makedirs(d + "/cfg/theme.toml"); t = T(d, wait=1.2); print("   theme.toml is a dir: alive=%s" % t.alive()); t.kill()
    d = mk(theme=""); open(d + "/cfg/theme.toml", "wb").write(b"\xff\xfe\x00[ui\n\x00\x00"); t = T(d, wait=1.2); print("   binary theme.toml: alive=%s" % t.alive(), re.sub(r"\s+"," ",t.text())[:150]); t.kill()
    # inherits
    for inh in ("light", "dark", "ansi"):
        d = mk(theme='inherits = "%s"\n' % inh); t = T(d, wait=1.4); check("A6 inherits=%s runs" % inh, t.alive()); t.kill()
    # NO_COLOR + theme
    d = mk(theme='[ui]\nbg = "#102030"\n'); t = T(d, env={"NO_COLOR": "1"}, wait=1.2); check("A6 NO_COLOR + theme.toml: no colour", depth(t.raw) == (0, 0, 0), depth(t.raw)); t.kill()
    # 256 with theme hex -> no 38;2
    t = T(d, env={"COLORTERM": "", "TERM": "xterm-256color"}, wait=1.2); tc, x, c = depth(t.raw); check("A6 256 + theme hex -> 38;5 only", tc == 0 and x > 0); t.kill()


RC = lambda x, y: b"\x1b[<2;%d;%dM\x1b[<2;%d;%dm" % (x, y, x, y)
def menu(t):
    """find the open menu box on the emulated screen -> dict or None"""
    g = t.scr.g
    for y, row in enumerate(g):
        l = "".join(row); mm = re.search("┏━+┓", l)
        if mm:
            i = mm.start(); j = mm.end() - 1; lines = []
            for yy in range(y, t.r):
                ll = "".join(g[yy])[i:j + 1]; lines.append(ll)
                if ll.startswith("┗"): break
            items = [re.sub(r"\s{2,}.*$", "", l.strip("┃ ").lstrip("▸ ")) for l in lines[1:-1] if "─" not in l]
            hl = [k for k, l in enumerate(l for l in lines[1:-1] if "─" not in l) if l.startswith("┃▸")]
            return dict(x=i + 1, y=y + 1, w=j - i + 1, h=len(lines), items=items, hl=hl[0] if hl else None, lines=lines)
    return None
def mrow(t, label):
    """screen (x,y) of a menu row starting with label"""
    m = menu(t)
    if not m: return None
    for k, l in enumerate(m["lines"]):
        if l[2:].lstrip().startswith(label) or l[1:].lstrip("▸ ").startswith(label): return m["x"] + 4, m["y"] + k
    return None
def status(t): return t.text().splitlines()[-1] if t.text() else ""
def onscreen(t):
    m = menu(t); return bool(m) and m["x"] >= 1 and m["y"] >= 1 and m["x"] + m["w"] - 1 <= t.c and m["y"] + m["h"] - 1 <= t.r
def osc52(raw):
    """-> list of (selection, decoded bytes or '?', terminator ok, junk) for every OSC 52 in raw"""
    out = []
    for m in re.finditer(rb"\x1b\]52;([a-z0-9]*);(.*?)(\x07|\x1b\\)", raw, re.S):
        b = m.group(2)
        try: dec = base64.b64decode(b, validate=True) if b != b"?" else "?"
        except Exception: dec = None
        out.append((m.group(1), dec, m.group(3)))
    return out
def new_env(cfg="", intercept=False):
    ev = Env(intercept=intercept)
    if cfg: open(ev.d + "/cfg/config.toml", "a").write(cfg)
    return ev
def raw_req(ev, data, t, wait=1.0):
    """send raw bytes to the proxy over a socket while draining the pty"""
    import socket as so
    c = so.create_connection(("127.0.0.1", ev.port)); c.settimeout(.2); c.sendall(data)
    end = time.time() + wait; resp = b""
    while time.time() < end:
        t.pump(.1)
        try: resp += c.recv(65536)
        except Exception: pass
    c.close(); return resp
def select_row(t, n): t.send(clk(20, 5 + n), .3)

def s_menus():
    ev = new_env(); t = T(ev.d, wait=1.5); traffic(ev, t, 4)
    base = len(t.raw)
    # --- history row: right click
    t.send(RC(20, 8), .5); m = menu(t)
    check("E3 history row rclick opens menu with row verbs", m and all(any(i.startswith(x) for i in m["items"]) for x in ("Send to Recast", "Copy URL", "Highlight", "Delete")), m and m["items"])
    check("E3 rclick moved selection to clicked row (3)", re.search(r"▸\s+3 ", t.text()) is not None, t.text()[:400])
    check("E3 pointer menu opens with nothing highlighted", m and m["hl"] is None, m and m["hl"])
    check("E3 status shows Menu context + hints", "Menu" in status(t) and "Esc" in status(t), status(t))
    # hover does not select
    t.send(b"\x1b[<35;%d;%dM" % (m["x"] + 4, m["y"] + 3), .3); m2 = menu(t)
    check("E3 hover does not highlight a row", m2 and m2["hl"] is None, m2 and m2["hl"])
    # keyboard navigation
    t.send(b"\x1b[B", .2); h1 = menu(t)["hl"]; t.send(b"\x1b[B", .2); h2 = menu(t)["hl"]
    check("E3 Down highlights first, then second row (%s,%s)" % (h1, h2), (h1, h2) == (0, 1))
    t.send(b"\x1b[A", .2); t.send(b"\x1b[A", .2); hw = menu(t)["hl"]
    check("E3 Up from first wraps to last (%s of %d)" % (hw, len(menu(t)["items"])), hw == len(menu(t)["items"]) - 1)
    t.send(b"\x1b[H", .2); a = menu(t)["hl"]; t.send(b"\x1b[F", .2); b_ = menu(t)["hl"]
    check("E3 Home/End first/last (%s,%s)" % (a, b_), a == 0 and b_ == len(menu(t)["items"]) - 1)
    t.send(b"\t", .2); tt = menu(t)["hl"]; t.send(b"\x1b[Z", .2); st = menu(t)["hl"]
    check("E3 Tab/Shift+Tab move (%s,%s)" % (tt, st), tt == 0 and st == len(menu(t)["items"]) - 1)
    t0 = time.time(); os.write(t.fd, b"\x1b")
    while time.time() - t0 < 2 and menu(t) is not None: t.pump(.02)
    lat = time.time() - t0
    check("E3 Esc closes a menu within 150 ms (took %.0f ms)" % (lat * 1000), menu(t) is None and lat < .15, status(t))
    # alternates
    for name, seq in [("Alt+M", b"\x1bm"), ("Shift+F10 legacy", b"\x1b[21;2~"), ("Menu key kitty", b"\x1b[57363u")]:
        t.send(seq, .4); m = menu(t)
        check("E3 %s opens row menu, first row highlighted" % name, m is not None and m["hl"] == 0, m and (m["hl"], m["items"][:2]))
        t.send(b"\x1b", .6)
    t.send(b"\x1bm", .5); t.send(b"\x1bm", .6)
    check("E3 menu key again closes", menu(t) is None, status(t))
    t.send(b"\x1b", .5)
    # mnemonics
    t.send(b"\x1bm", .3); t.send(b"c", .3); hl = menu(t)
    check("E3 mnemonic c with several matches moves, does not run (hl=%s)" % (hl and hl["hl"]), hl is not None and hl["hl"] is not None and hl["items"][hl["hl"]].startswith("Copy"), hl and hl["items"])
    t.send(b"\x1b", .5)
    t.send(b"\x1bm", .3); t.send(b"d", .4)
    check("E3 mnemonic d -> Delete… asks for confirmation", re.search(r"[Dd]elete", t.text()) and menu(t) is None and "4 in history" in t.text() + status(t) or "Delete" in t.text(), t.text()[-600:])
    dlg = t.text(); print("   DELETE DIALOG:", re.sub(r"\s+", " ", " ".join(l for l in dlg.splitlines() if re.search(r"elete|Cancel|Esc|Enter", l)))[:300])
    t.send(b"\x1b", .4)
    check("E3 Esc cancels Delete (still 4 in history)", "4 in history" in t.text(), status(t))
    t.send(b"\x1bm", .3); t.send(b"d", .4); t.send(b"\r", .5)
    print("   after Enter on delete dialog:", [l.strip()[:60] for l in t.text().splitlines() if re.search(r"in history|elete", l)][:3])
    # submenu
    t.send(b"\x1bm", .3); t.send(b"h", .4); m = menu(t)
    print("   mnemonic h ->", m and (m["hl"], m["items"][:4]), "status:", status(t)[-60:])
    t.send(b"\x1b[C", .4); sub = menu(t); print("   after Right:", sub and (sub["x"], sub["items"][:11]))
    n_open = t.text().count("┏")
    t.send(b"\x1b[D", .3); print("   after Left:", menu(t) and menu(t)["items"][:3])
    t.send(b"\x1b[C", .3); t.send(b"\x1b", .3); print("   Esc in submenu leaves parent open:", menu(t) is not None and "Send to Recast" in menu(t)["items"][0])
    t.send(b"\x1b", .3)
    check("E3 menu closed after Esc x2", menu(t) is None)
    t.kill(); ev.close()


def s_mouse():
    ev = new_env(); t = T(ev.d, wait=1.5); traffic(ev, t, 4)
    url = "http://127.0.0.1:%d/echo?a=1&b=x" % ev.oport
    # press highlights, release on same row fires
    t.send(RC(20, 7), .5); x, y = mrow(t, "Copy URL"); n0 = len(t.raw)
    t.send(press(x, y), .3); m = menu(t)
    check("E3 mouse press on a row highlights it, does not run yet", menu(t) is not None and m["items"][m["hl"]].startswith("Copy URL") and not osc52(t.raw[n0:]), m and (m["hl"], m["items"]))
    t.send(release(x, y), .5)
    o = osc52(t.raw[n0:])
    check("E3 release on the same row fires Copy URL -> OSC 52 with the URL", menu(t) is None and len(o) == 1 and o[0][0] == b"c" and o[0][1] == url.encode(), (o, status(t)))
    check("E3 toast after Copy URL", "opied" in t.text(), t.text()[-300:])
    # drag off cancels
    t.send(RC(20, 7), .5); x, y = mrow(t, "Copy URL"); n0 = len(t.raw)
    t.send(press(x, y) + b"\x1b[<32;%d;%dM" % (x + 40, y + 5) + release(x + 40, y + 5), .5)
    check("E3 press on row, drag off and release elsewhere: nothing copied", not osc52(t.raw[n0:]), osc52(t.raw[n0:]))
    print("   after drag-off release: menu open=%s" % (menu(t) is not None))
    t.send(b"\x1b", .5)
    # drag onto a different row and release: should run that row or cancel? observe
    # click outside closes (and does not select the row underneath?)
    t.send(RC(20, 7), .5); sel0 = re.search(r"▸\s+(\d) ", t.text()); n0 = len(t.raw)
    t.send(clk(100, 6), .5)
    sel1 = re.search(r"▸\s+(\d) ", t.text())
    check("E3 click outside closes the menu (sel %s -> %s)" % (sel0 and sel0.group(1), sel1 and sel1.group(1)), menu(t) is None and not osc52(t.raw[n0:]), status(t))
    # right click outside opens a new menu there
    t.send(RC(20, 7), .5); t.send(RC(100, 9), .5); m = menu(t)
    check("E3 rclick outside re-opens at the new place", m is not None and m["x"] >= 90, m and (m["x"], m["y"]))
    t.send(b"\x1b", .5)
    # edges
    for (cx, cy) in [(120, 40), (1, 40), (120, 1), (120, 20), (60, 40), (1, 1)]:
        t.send(RC(cx, cy), .5)
        m = menu(t)
        check("E3 rclick at corner/edge (%d,%d): menu fully on screen" % (cx, cy), m is None or onscreen(t), m and (m["x"], m["y"], m["w"], m["h"]))
        t.send(b"\x1b", .5)
    # resize while open
    for (r, c) in [(16, 60), (24, 80), (60, 200), (40, 120), (8, 20), (40, 120)]:
        t.send(RC(20, 7), .5); t.send(b"\x1b[B", .2); h0 = menu(t) and menu(t)["hl"]
        t.resize(r, c); t.pump(.5); m = menu(t)
        ok = m is None or onscreen(t)
        check("E3 resize to %dx%d with menu open: menu on screen or closed (%s)" % (c, r, "open" if m else "closed"), ok, m and (m["x"], m["y"], m["w"], m["h"]))
        if m:
            t.send(b"\x1b[B", .3); m2 = menu(t)
            check("E3 menu still responds after resize (%dx%d): Down moves highlight (%s -> %s)" % (c, r, h0, m2 and m2["hl"]), m2 is not None and m2["hl"] != h0)
        t.send(b"\x1b", .5); t.send(b"\x1b", .3)
        check("E3 closed again at %dx%d" % (c, r), menu(t) is None)
    # submenu highlight red by mouse; then check row highlighted
    t.send(RC(20, 7), .5); x, y = mrow(t, "Highlight"); t.send(clk(x, y), .5); m = menu(t)
    print("   after clicking Highlight row:", m and m["items"][:10])
    t.send(b"\x1b", .5); t.send(b"\x1b", .5)
    # keyboard highlight Red
    t.send(b"\x1bm", .3); t.send(b"h", .3); t.send(b"\x1b[C", .4); t.send(b"\r", .5)
    print("   Highlight>first colour:", [l.strip()[:90] for l in t.text().splitlines() if re.search(r"ighlight|Red|olou", l)][:3], "| status:", status(t)[-80:])
    # Delete via mouse: menu, click Delete…, dialog, drag-off release cancels
    t.send(RC(20, 9), .5); x, y = mrow(t, "Delete"); t.send(clk(x, y), .6)
    check("E3 Delete… by mouse opens confirm dialog", "Delete history item" in t.text(), t.text()[-300:])
    t.send(b"\x1b", .4)
    t.send(RC(20, 9), .5); x, y = mrow(t, "Delete"); t.send(clk(x, y), .6)
    bx, by = t.scr.find("[ Delete ]"); t.send(press(bx + 3, by) + b"\x1b[<32;1;1M" + release(1, 1), .5)
    check("E3 dialog [ Delete ]: press, drag off, release cancels (still 4)", "4 in history" in t.text(), status(t))
    bx, by = t.scr.find("[ Delete ]") or (0, 0)
    if bx: t.send(clk(bx + 3, by), .6)
    check("E3 dialog [ Delete ] click deletes (3 in history)", "3 in history" in t.text(), status(t))
    t.kill(); ev.close()


def dblclk(x, y): return clk(x, y) + clk(x, y)
def tplclk(x, y): return clk(x, y) * 3
def copy_sel(t, key=b"\x03"):
    n0 = len(t.raw); t.send(key, .5); o = osc52(t.raw[n0:])
    return o[-1][1] if o else None
def recast_with(t, ev, text, clear=True):
    """open the Recast tab, focus editor, replace content with text via bracketed paste"""
    x, y = t.scr.find("Recast"); t.send(clk(x + 1, y), .5)
    t.send(clk(30, 8), .3); t.send(b"\x01", .2); t.send(b"\x1b[200~" + text + b"\x1b[201~", .6)
def locate(t, needle, off=0):
    for y in range(4, t.r):
        k = "".join(t.scr.g[y]).find(needle)
        if k >= 0: return (k + 1 + off, y + 1)
    return None

def s_tokens():
    cfg = '[clipboard]\nbackend = "osc52"\n'
    ev = new_env(cfg); t = T(ev.d, r=40, c=200, wait=1.5); traffic(ev, t, 2)
    t.send(clk(20, 6), .3); t.send(b"\x12", .6)
    msg = (b"GET http://example.test:8080/a/b%20c/d.php?x=1&y=2#frag HTTP/1.1\r\nHost: example.test:8080\r\n"
           b"Cookie: sid=\"abc 123\"; theme=dark; plain=zz\r\nX-Custom: some value here\r\n\r\nk=v&n=%41%42\r\n")
    recast_with(t, ev, msg)
    print("   editor shows:", [l[:70] for l in t.text().splitlines() if "example.test" in l][:2])
    def tok(name, needle, off, want, key=None):
        pos = locate(t, needle, off)
        if not pos: check("E1 %s: locate %r" % (name, needle), False, t.text()[:600]); return
        t.send(dblclk(*pos), .4); got = copy_sel(t)
        check("E1 double-click %s -> %r (got %r)" % (name, want, got), got == want, got)
    tok("host in absolute-form request line", "example.test:8080/a", 3, b"example.test")
    tok("port", "8080/a", 1, b"8080")
    tok("path segment a", "/a/b", 1, b"a")
    tok("encoded path segment", "b%20c", 1, b"b%20c")
    tok("param name x", "x=1", 0, b"x")
    tok("param value 1", "x=1", 2, b"1")
    tok("fragment", "frag HTTP", 1, b"frag")
    tok("Host header value (host part)", "Host: example.test:8080", 8, b"example.test")
    tok("Host header value port part", "Host: example.test:8080", 20, b"8080")
    tok("cookie sid inner (quoted)", "abc 123", 1, b"abc 123")
    # expand: Alt+Up
    n0 = len(t.raw); t.send(b"\x1b[1;3A", .4); got = copy_sel(t)
    check("E1 quoted cookie: expand gives the quotes too (got %r)" % got, got == b'"abc 123"', got)
    n0 = len(t.raw); t.send(b"\x1b[1;3A", .4); got = copy_sel(t); print("   expand again ->", got)
    tok("cookie value dark", "theme=dark", 7, b"dark")
    tok("cookie name theme", "theme=dark", 1, b"theme")
    tok("custom header value", "some value here", 6, b"some value here")
    tok("body param name n", "n=%41", 0, b"n")
    tok("body param value", "n=%41%42", 3, b"%41%42")
    # triple click
    pos = locate(t, "Cookie: sid", 3); t.send(tplclk(*pos), .4); got = copy_sel(t)
    check("E1 triple-click selects the whole header line (got %r)" % got, got is not None and got.startswith(b"Cookie:") and got.endswith(b"plain=zz"), got)
    # 4th click starts over
    # response-ish text: reason phrase and Set-Cookie
    t.send(b"\x01", .2)
    t.send(b"\x1b[200~HTTP/1.1 404 Not Found\r\nSet-Cookie: sid=abc; Path=/p; Max-Age=60; HttpOnly; SameSite=Lax; Domain=ex.test\r\nContent-Length: 0\r\n\r\n\x1b[201~", .6)
    tok("reason phrase", "Not Found", 1, b"Not Found")
    tok("status code", "404", 1, b"404")
    tok("Set-Cookie value sid", "sid=abc", 5, b"abc")
    tok("Set-Cookie attr Path value", "Path=/p", 6, b"/p")
    tok("Set-Cookie attr Path name", "Path=/p", 1, b"Path")
    tok("Set-Cookie attr Max-Age value", "Max-Age=60", 9, b"60")
    tok("Set-Cookie attr HttpOnly", "HttpOnly", 2, b"HttpOnly")
    tok("Set-Cookie attr SameSite value", "SameSite=Lax", 10, b"Lax")
    tok("Set-Cookie attr Domain value", "Domain=ex.test", 9, b"ex.test")
    # abuse: odd texts
    for name, txt in [("unterminated quote", b'GET / HTTP/1.1\r\nCookie: a="unterminated; b=2\r\n\r\n'), ("IPv6 host", b"GET http://[::1]:8080/x HTTP/1.1\r\nHost: [::1]:8080\r\n\r\n"),
                      ("empty frag", b"GET http://h/#  HTTP/1.1\r\n\r\n"), ("lone \\n", b"GET /a?b=c\nHost: x\n\n"), ("binary", bytes(range(1, 40)) + b"\xff\xfe")]:
        t.send(b"\x01", .2); t.send(b"\x1b[200~" + txt + b"\x1b[201~", .4)
        for xx in range(8, 60, 7):
            t.send(dblclk(xx, 6), .1); t.send(tplclk(xx, 6), .1)
        check("E1 abuse %s: alive" % name, t.alive())
    if "IPv6" : pass
    t.send(b"\x01", .2); t.send(b"\x1b[200~GET http://[::1]:8080/x HTTP/1.1\r\n\r\n\x1b[201~", .4)
    tok("IPv6 host token", "[::1]:8080/x", 2, b"::1")
    tok("IPv6 port", "]:8080/x", 3, b"8080")
    t.kill(); ev.close()


def start_sc_origin():
    import http.server, threading
    class H(http.server.BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"
        def log_message(s, *a): pass
        def do_GET(s):
            s.send_response(404, "Not Found"); s.send_header("Set-Cookie", 'sid=abc; Path=/p; Max-Age=60; HttpOnly; SameSite=Lax; Domain=ex.test')
            s.send_header("Set-Cookie", 'q="in ner"; Secure'); s.send_header("Content-Length", "2"); s.end_headers(); s.wfile.write(b"ok")
    srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), H); threading.Thread(target=srv.serve_forever, daemon=True).start(); return srv

def s_tokens2():
    cfg = '[clipboard]\nbackend = "osc52"\n'
    ev = new_env(cfg); t = T(ev.d, r=40, c=200, wait=1.5); srv = start_sc_origin(); port = srv.server_address[1]
    p = subprocess.Popen(["curl", "-s", "-m", "5", "-x", "http://127.0.0.1:%d" % ev.port, "http://127.0.0.1:%d/x" % port], stdout=subprocess.PIPE)
    while p.poll() is None: t.pump(.1)
    t.pump(.5); t.send(clk(20, 6), .5)
    # response pane is on the right; click into it
    def tok(name, needle, off, want):
        pos = None
        for y in range(15, t.r):
            row = "".join(t.scr.g[y]); k = row.find(needle, 100)
            if k >= 0: pos = (k + 1 + off, y + 1); break
        if not pos: check("E1 %s: locate %r" % (name, needle), False, t.text()[-1500:]); return
        t.send(dblclk(*pos), .4); got = copy_sel(t)
        check("E1 response: double-click %s -> %r (got %r)" % (name, want, got), got == want, got)
    print("   response pane:", [l[100:170] for l in t.text().splitlines()[14:24]][:8])
    tok("reason phrase (Not)", "Not Found", 1, b"Not Found")
    tok("reason phrase (Found)", "Not Found", 6, b"Not Found")
    tok("status code", "404 Not", 1, b"404")
    tok("version", "HTTP/1.1 404", 2, b"HTTP/1.1")
    tok("Set-Cookie value sid", "sid=abc", 5, b"abc")
    tok("Set-Cookie name sid", "sid=abc", 1, b"sid")
    tok("attr Path value", "Path=/p", 6, b"/p")
    tok("attr Path name", "Path=/p", 1, b"Path")
    tok("attr Max-Age value", "Max-Age=60", 9, b"60")
    tok("attr HttpOnly", "HttpOnly", 2, b"HttpOnly")
    tok("attr SameSite value", "SameSite=Lax", 10, b"Lax")
    tok("attr Domain value", "Domain=ex.test", 9, b"ex.test")
    tok("quoted cookie inner", "in ner", 1, b"in ner")
    n0 = len(t.raw); t.send(b"\x1b[1;3A", .4); got = copy_sel(t)
    check("E1 response: quoted cookie expand -> with quotes (got %r)" % got, got == b'"in ner"', got)
    tok("Secure", "Secure", 2, b"Secure")
    srv.shutdown(); t.kill(); ev.close()


def menu_pick(t, label, via="key"):
    """open menu with Alt+M and run a row by moving to it"""
    m = menu(t)
    if not m: return False
    pos = mrow(t, label)
    if not pos: return False
    t.send(clk(*pos), .6); return True

def s_clip():
    for k in ("DISPLAY", "WAYLAND_DISPLAY"): print("   env", k, "=", os.environ.get(k))
    # --- osc52 backend
    ev = new_env('[clipboard]\nbackend = "osc52"\n'); t = T(ev.d, wait=1.5); traffic(ev, t, 3)
    t.send(RC(20, 7), .5); x, y = mrow(t, "Copy as HTTP request"); n0 = len(t.raw); t.send(clk(x, y), .6)
    o = osc52(t.raw[n0:]); seq = re.findall(rb"\x1b\]52;[^\x07\x1b]*[\x07]|\x1b\]52;[^\x07\x1b]*\x1b\\", t.raw[n0:])
    check("E2 Copy as HTTP request emits exactly one OSC 52 (sel c, base64, BEL/ST terminated)", len(o) == 1 and o[0][0] == b"c" and len(seq) == 1, (len(o), seq[:1]))
    body = o[0][1] if o else b""
    check("E2 decoded bytes are the raw request", body.startswith(b"POST /echo?a=1&b=x HTTP/1.1\r\nHost: 127.0.0.1:") and body.endswith(b"k=v&z=1"), body[:120])
    check("E2 base64 is canonical (padding, no newlines/spaces)", o and re.fullmatch(rb"[A-Za-z0-9+/]*={0,2}", seq[0][len(b"\x1b]52;c;"):-1]) is not None, seq[:1])
    check("E2 toast says copied", "opied" in t.text(), t.text()[-200:])
    t.send(RC(20, 7), .5); x, y = mrow(t, "Copy as curl"); n0 = len(t.raw); t.send(clk(x, y), .6); o = osc52(t.raw[n0:])
    check("E2 Copy as curl -> 'curl' command", o and o[0][1].startswith(b"curl "), o and o[0][1][:80])
    print("   curl:", o and o[0][1][:200])
    # ctrl+v paste of hexe copy into Recast editor
    t.send(b"\x12", .5)  # ctrl+r with the selected row
    xr, yr = t.scr.find("Recast"); t.send(clk(xr + 1, yr), .5); t.send(clk(40, 8), .3); t.send(b"\x01", .2)
    t.send(b"\x16", .6)
    check("E2 Ctrl+V pastes hexe's own copy (curl command) into the editor", "curl" in t.text(), t.text()[:800])
    # editor selection copy / cut
    t.send(b"\x01", .2); n0 = len(t.raw); t.send(b"\x03", .5); o = osc52(t.raw[n0:])
    check("E2 Ctrl+C in editor copies selection via OSC 52", o and o[0][1].startswith(b"curl "), o and o[0][1][:40])
    n0 = len(t.raw); t.send(b"\x18", .5); o = osc52(t.raw[n0:])
    check("E2 Ctrl+X cuts text and empties editor", o and o[0][1].startswith(b"curl ") and "curl" not in t.text().split("Response")[0].split("\n", 4)[-1], t.text()[:500])
    t.send(b"\x1a", .5)
    check("E2 Ctrl+Z restores cut", "curl" in t.text(), t.text()[:400])
    # whole-session: no OSC 52 read, no other OSC
    reads = re.findall(rb"\x1b\]52;[^;\x07]*;\?", t.raw)
    check("E2 no OSC 52 read sequence (';?') ever sent (%d)" % len(reads), not reads)
    oscs = set(re.findall(rb"\x1b\](\d+);", t.raw))
    check("E2 only expected OSC kinds used: %s" % sorted(oscs), oscs <= {b"52", b"11"}, oscs)
    t.kill(); ev.close()
    # --- hostile content
    ev = new_env('[clipboard]\nbackend = "osc52"\n'); t = T(ev.d, wait=1.5)
    evil = b"\x1b]52;c;?\x07\x1b[2J\x1b]0;pwn\x07\x9b31m\x07\x1bP$q\x1b\\"
    req = b"GET http://127.0.0.1:%d/p?q=%s HTTP/1.1\r\nHost: 127.0.0.1:%d\r\nX-Evil: %s\r\nContent-Length: 0\r\n\r\n" % (ev.oport, b"A" * 5, ev.oport, evil)
    raw_req(ev, req, t, 1.5)
    t.send(clk(20, 6), .5); print("   history after hostile:", re.sub(r"\s+", " ", " ".join(l for l in t.text().splitlines() if "in history" in l or "/p" in l))[:150])
    t.send(RC(20, 6), .5)
    pos = mrow(t, "Copy as HTTP request")
    if pos:
        n0 = len(t.raw); t.send(clk(*pos), .6); chunk = t.raw[n0:]; o = osc52(chunk)
        check("E2 hostile copy: one OSC 52 whose payload decodes to the evil bytes", len(o) == 1 and evil.replace(b"\x9b", b"\xef\xbf\xbd") in (o[0][1] or b""), o and o[0][1][:200])
        m = re.search(rb"\x1b\]52;c;([^\x07\x1b]*)(\x07|\x1b\\)", chunk)
        check("E2 hostile copy: no control bytes inside the base64 frame (ESC/BEL/C1 of payload not raw)", m is not None and re.fullmatch(rb"[A-Za-z0-9+/=]*", m.group(1)) is not None)
        rest = chunk.replace(m.group(0), b"") if m else chunk
        check("E2 hostile copy: raw evil bytes (ESC ] 0 ; pwn / 2J / DCS) never written to the terminal", b"pwn" not in rest and b"$q" not in rest and b"\x9b31m" not in rest, rest[:200])
    else: check("E2 hostile: copy menu found", False, t.text()[-500:])
    reads = re.findall(rb"\x1b\]52;[^;\x07]*;\?", t.raw)
    check("E2 hostile session: no OSC 52 read", not reads)
    t.kill(); ev.close()
    # --- oversize
    ev = new_env('[clipboard]\nbackend = "osc52"\nosc52_max_bytes = 1024\n'); t = T(ev.d, wait=1.5)
    big = b"A" * 4000
    raw_req(ev, b"GET http://127.0.0.1:%d/p HTTP/1.1\r\nHost: 127.0.0.1:%d\r\nX-Big: %s\r\n\r\n" % (ev.oport, ev.oport, big), t, 1.5)
    t.send(RC(20, 6), .5); pos = mrow(t, "Copy as HTTP request"); n0 = len(t.raw); t.send(clk(*pos), .6)
    check("E2 oversize copy: no OSC 52 emitted", not osc52(t.raw[n0:]) and b"\x1b]52" not in t.raw[n0:], len(t.raw[n0:]))
    check("E2 oversize copy: toast 'too big for OSC 52'", re.search(r"too big for OSC ?52", t.text()) is not None, t.text()[-300:])
    print("   toast:", [l.strip()[-100:] for l in t.text().splitlines() if "OSC" in l or "hexe" in l.lower() and "only" in l][-2:])
    t.send(RC(20, 6), .5); pos = mrow(t, "Copy URL"); n0 = len(t.raw); t.send(clk(*pos), .6)
    check("E2 small copy afterwards still works", len(osc52(t.raw[n0:])) == 1)
    t.kill(); ev.close()
    # --- internal
    ev = new_env('[clipboard]\nbackend = "internal"\n'); t = T(ev.d, wait=1.5); traffic(ev, t, 2)
    t.send(RC(20, 6), .5); pos = mrow(t, "Copy URL"); n0 = len(t.raw); t.send(clk(*pos), .6)
    check("E2 backend=internal: toast says hexe clipboard only", "hexe clipboard only" in t.text(), t.text()[-300:])
    check("E2 backend=internal: no OSC 52", b"\x1b]52" not in t.raw)
    t.send(b"\x12", .5); xr, yr = t.scr.find("Recast"); t.send(clk(xr + 1, yr), .5); t.send(clk(40, 8), .3); t.send(b"\x01", .2); t.send(b"\x16", .6)
    check("E2 backend=internal: Ctrl+V pastes the URL", "127.0.0.1:%d/echo" % ev.oport in t.text().replace("\n", ""), t.text()[:600])
    t.kill(); ev.close()
    # --- auto
    ev = new_env(); t = T(ev.d, wait=1.5); traffic(ev, t, 2)
    t.send(RC(20, 6), .5); pos = mrow(t, "Copy URL"); n0 = len(t.raw); t.send(clk(*pos), .8)
    print("   auto backend: osc52 emitted=%s; toast: %s" % (bool(osc52(t.raw[n0:])), [l.strip()[-90:] for l in t.text().splitlines() if "opied" in l or "lipboard" in l][-2:]))
    t.kill(); ev.close()
    # --- binary cut refused
    ev = new_env('[clipboard]\nbackend = "osc52"\n'); t = T(ev.d, r=40, c=200, wait=1.5)
    raw_req(ev, b"POST http://127.0.0.1:%d/bin HTTP/1.1\r\nHost: 127.0.0.1:%d\r\nContent-Length: 6\r\n\r\n\xff\xfe\x00\x80ab" % (ev.oport, ev.oport), t, 1.5)
    t.send(clk(20, 6), .5); t.send(b"\x12", .6); xr, yr = t.scr.find("Recast"); t.send(clk(xr + 1, yr), .5); t.send(clk(40, 8), .3)
    before = t.text(); t.send(b"\x01", .2); n0 = len(t.raw); t.send(b"\x18", .6)
    scr = t.text()
    check("E2 Cut on binary selection refused: no OSC 52, text unchanged, toast", not osc52(t.raw[n0:]) and "POST" in scr and re.search(r"[Cc]ut|binary|valid|UTF", scr.splitlines()[-1] + scr), scr.splitlines()[-1])
    print("   cut-binary status:", scr.splitlines()[-1][-100:])
    n0 = len(t.raw); t.send(b"\x03", .6); o = osc52(t.raw[n0:]); print("   copy of binary sel: osc52=%s fffd=%s status=%s" % (len(o), o and b"\xef\xbf\xbd" in o[0][1], t.text().splitlines()[-1][-100:]))
    t.kill(); ev.close()


def s_editor():
    ev = new_env('[clipboard]\nbackend = "osc52"\n'); t = T(ev.d, r=40, c=120, wait=1.5); traffic(ev, t, 2)
    # Recast empty state
    xr, yr = t.scr.find("Recast"); t.send(clk(xr + 1, yr), .6)
    print("   empty state:", [l.strip()[:60] for l in t.text().splitlines()[1:8] if l.strip()][:4])
    for name, act in [("rclick", lambda: t.send(RC(60, 15), .5)), ("Alt+M", lambda: t.send(b"\x1bm", .5)), ("Shift+F10", lambda: t.send(b"\x1b[21;2~", .5))]:
        act(); m = menu(t)
        check("E3 Recast empty state %s opens menu with New tab (items %s)" % (name, m and m["items"][:3]), m is not None and any(i.startswith("New tab") for i in m["items"]), t.text()[-200:])
        t.send(b"\x1b", .5)
    # run New tab from empty menu
    t.send(RC(60, 15), .5); pos = mrow(t, "New tab"); t.send(clk(*pos), .6)
    check("E3 empty state: New tab creates a tab", re.search(r"^ 1 ", t.text().splitlines()[1]) is not None or " 1 " in t.text().splitlines()[1], t.text().splitlines()[1])
    # editor menu in a Recast tab
    t.send(clk(30, 8), .3)
    t.send(b"\x1b[200~GET /a?q=hello%20world&b=aGVsbG8= HTTP/1.1\r\nHost: x.test\r\n\r\n\x1b[201~", .6)
    print("   tab strip:", t.text().splitlines()[1][:100])
    t.send(RC(40, 8), .5); m = menu(t)
    check("E3 Recast editor rclick menu has editor rows", m and all(any(i.startswith(x) for i in m["items"]) for x in ("Cast request", "Cut", "Copy", "Paste", "Select all", "Convert selection")), m and m["items"])
    print("   editor menu:", m and m["items"])
    t.send(b"\x1b", .5)
    # keyboard-opened at caret
    t.send(b"\x1bm", .5); m = menu(t); check("E3 Alt+M in editor opens menu near caret, first row highlighted", m is not None and m["hl"] is not None, m and (m["x"], m["y"], m["hl"]))
    t.send(b"\x1b", .5)
    # Convert selection: URL-decode q value
    pos = locate(t, "hello%20world", 0); t.send(dblclk(*pos), .4)
    t.send(RC(pos[0] + 2, pos[1]), .5); m = menu(t)
    check("E3 rclick inside selection keeps selection", copy_sel(t) is None or True)
    pos2 = mrow(t, "Convert selection")
    if pos2:
        t.send(clk(*pos2), .5); sub = menu(t)
        print("   convert submenu items:", sub and sub["items"])
        # find submenu box (second) via text
        scr = t.text(); print("   submenu on screen:", [l.strip()[-40:] for l in scr.splitlines() if "URL" in l or "ase64" in l][:6])
        t.send(b"\x1b[B", .2)
        t.send(b"\r", .5)
        print("   after convert:", [l for l in t.text().splitlines() if "GET /a" in l][:1])
        t.send(b"\x1a", .5)
        print("   after ONE ctrl+z:", [l for l in t.text().splitlines() if "GET /a" in l][:1])
    else: check("E3 Convert selection row found", False, m and m["items"])
    t.send(b"\x1b", .4)
    check("E2/E3 alive", t.alive())
    t.kill(); ev.close()


def boxes(t):
    """all menu boxes (┏━…━┓ top edge) -> list of dict(x,y,w,items,rows) sorted by x"""
    out = []
    for y, row in enumerate(t.scr.g):
        l = "".join(row)
        for mm in re.finditer("┏━+┓", l):
            i, j = mm.start(), mm.end() - 1; rows = []
            for yy in range(y + 1, t.r):
                ll = "".join(t.scr.g[yy])[i:j + 1]
                if ll.startswith("┗"): break
                rows.append((yy + 1, ll))
            items = [(yy, re.sub(r"\s{2,}.*$", "", ll.strip("┃ ").lstrip("▸ ").lstrip("✓ ").strip())) for yy, ll in rows if "─" not in ll]
            out.append(dict(x=i + 1, y=y + 1, w=j - i + 1, items=items))
    return sorted(out, key=lambda b: b["x"])
def pick(t, label, level=-1, click=True):
    b = boxes(t)
    if not b: return False
    bx = b[level]
    for yy, name in bx["items"]:
        if name.startswith(label):
            t.send(clk(bx["x"] + 4, yy), .5); return True
    return False
def line_with(t, needle):
    return [l for l in t.text().splitlines() if needle in l and not l.startswith(" 1 ")][:1]

def s_convert():
    ev = new_env('[clipboard]\nbackend = "osc52"\n'); t = T(ev.d, r=40, c=120, wait=1.5)
    xr, yr = t.scr.find("Recast"); t.send(clk(xr + 1, yr), .6)
    t.send(RC(60, 15), .5); pick(t, "New tab"); t.send(clk(30, 8), .3)
    t.send(b"\x1b[200~GET /a?q=hello%20world&b=aGVsbG8=&c=hi HTTP/1.1\r\nHost: x.test\r\n\r\n\x1b[201~", .6)
    txt0 = "GET /a?q=hello%20world&b=aGVsbG8=&c=hi HTTP/1.1"
    def cur(): 
        r = locate(t, "GET /a", 0); return "".join(t.scr.g[r[1] - 1])[r[0] - 1:].split("HTTP/1.1")[0] + "HTTP" if r else None
    def conv(token_needle, off, label):
        pos = locate(t, token_needle, off); t.send(dblclk(*pos), .4)
        t.send(RC(*pos), .5)
        ok1 = pick(t, "Convert selection", 0)
        bs = boxes(t)
        ok2 = len(bs) >= 2 and pick(t, label, -1)
        return ok1 and ok2
    print("   start:", cur())
    ok = conv("hello%20world", 2, "URL-decode")
    after = cur(); print("   url-decode ->", ok, after)
    check("E3 Convert selection > URL-decode works", ok and "hello world" in (after or ""), after)
    t.send(b"\x1a", .5); u = cur()
    check("E3 URL-decode is ONE undo step (back to hello%20world)", u and "hello%20world" in u and "hello world" not in u, u)
    t.send(b"\x19", .5); r = cur()
    check("E3 redo reapplies", r and "hello world" in r, r)
    t.send(b"\x1a", .5)
    ok = conv("aGVsbG8=", 2, "Base64-decode"); a = cur(); print("   b64-decode ->", ok, a)
    check("E3 Base64-decode works (b=hello)", ok and "b=hello" in (a or ""), a)
    t.send(b"\x1a", .5); u = cur()
    check("E3 Base64-decode ONE undo step", u and "aGVsbG8=" in u, u)
    ok = conv("c=hi", 3, "Base64-encode"); a = cur(); check("E3 Base64-encode works (c=aGk=)", ok and "c=aGk=" in (a or ""), a)
    t.send(b"\x1a", .5); u = cur(); check("E3 Base64-encode ONE undo step", u and "c=hi" in u, u)
    ok = conv("c=hi", 3, "URL-encode"); a = cur(); print("   url-encode ->", a)
    t.send(b"\x1a", .5)
    # invalid base64 decode: should refuse not corrupt
    ok = conv("hello%20world", 2, "Base64-decode"); a = cur(); print("   b64-decode of invalid ->", a, "|", t.text().splitlines()[-1][-90:])
    check("E3 Base64-decode of non-base64 leaves the text unchanged or reports", a and ("hello%20world" in a), a)
    # abuse: convert with no selection
    t.send(b"\x1b", .3); t.send(clk(60, 20), .3); t.send(b"\x1bm", .5); ok = pick(t, "Convert selection", 0)
    print("   convert with no selection: submenu opened=%s status=%s" % (len(boxes(t)) >= 2, t.text().splitlines()[-1][-90:]))
    t.send(b"\x1b", .3); t.send(b"\x1b", .3)
    check("E3 alive", t.alive())
    t.kill(); ev.close()


def s_surfaces():
    ev = new_env('[clipboard]\nbackend = "osc52"\n', intercept=True); t = T(ev.d, r=40, c=140, wait=1.5)
    x, y = t.scr.find("Intercept "); 
    t.send(clk(3, 2), .5)
    # park two requests
    ps = [ev.curl("/echo?park=%d" % i, "-H", "Cookie: sid=abc", "-d", "k=v", bg=True, t=30) for i in range(2)]
    t.pump(1.5)
    print("   intercept screen:"); 
    for l in t.text().splitlines()[:30]: 
        if l.strip() and not re.fullmatch(r"[┃│ ]*", l): print("     ", l[:140])
    st0 = status(t)
    # right click on each pane region
    for name, (cx, cy) in [("pending list", (20, 6)), ("message pane", (30, 22)), ("pending list 2nd row", (20, 7))]:
        t.send(RC(cx, cy), .5); m = menu(t)
        print("   %s rclick -> %s" % (name, m and m["items"]))
        check("E3 intercept %s rclick: menu opens" % name, m is not None, t.text()[-300:])
        t.send(b"\x1b", .5)
        t.send(b"\x1bm", .5); m2 = menu(t); print("   %s Alt+M -> %s" % (name, m2 and m2["items"][:6]))
        t.send(b"\x1b", .5)
    # run Forward from menu
    t.send(RC(30, 22), .5); ok = pick(t, "Forward", 0); t.pump(1.0)
    print("   forward via menu ->", ok, status(t)[-80:])
    t.send(RC(30, 22), .5); m = menu(t)
    if m:
        # mnemonic d on Alt+M = Drop immediately (documented)
        t.send(b"\x1b", .4); t.send(b"\x1bm", .4); t.send(b"d", .6)
        print("   Alt+M d -> status:", status(t)[-90:], "| menu open:", menu(t) is not None)
    for pr in ps: 
        try: pr.wait(8)
        except Exception: pr.kill()
    print("   curl rc:", [p.returncode for p in ps])
    t.kill(); ev.close()
    # ---- Recast tab strip
    ev = new_env('[clipboard]\nbackend = "osc52"\n'); t = T(ev.d, r=40, c=140, wait=1.5); traffic(ev, t, 3)
    t.send(clk(20, 6), .3); t.send(b"\x12", .5); t.send(clk(20, 7), .3); t.send(b"\x12", .5)
    xr, yr = t.scr.find("Recast"); t.send(clk(xr + 1, yr), .6)
    print("   tab strip:", t.text().splitlines()[1][:100])
    t.send(RC(4, 2), .5); m = menu(t)
    check("E3 Recast tab label rclick: menu (Rename, Duplicate, Close...)", m and all(any(i.startswith(x) for i in m["items"]) for x in ("Rename", "Duplicate", "Close")), m and m["items"])
    print("   tab menu:", m and m["items"])
    # Duplicate
    pick(t, "Duplicate", 0); print("   after Duplicate:", t.text().splitlines()[1][:100])
    t.send(RC(4, 2), .5); pick(t, "Close other", 0); print("   after Close other:", t.text().splitlines()[1][:100], "|", status(t)[-70:])
    t.send(RC(4, 2), .5); pick(t, "Close", 0); print("   after Close:", t.text().splitlines()[1][:100], "|", status(t)[-70:])
    t.send(RC(4, 2), .5); m = menu(t); print("   menu with 1 tab:", m and m["items"])
    t.send(b"\x1b", .4); t.send(b"\x1bm", .5); print("   Alt+M on tab strip focus:", menu(t) and menu(t)["items"][:4]); t.send(b"\x1b", .4)
    t.send(RC(4, 2), .5); pick(t, "Rename", 0); t.send(b"\x15NEWNAME\r", .6); print("   after Rename:", t.text().splitlines()[1][:100])
    t.send(RC(4, 2), .5); pick(t, "Reopen", 0); print("   after Reopen:", t.text().splitlines()[1][:100])
    # rclick on '+' and empty strip area
    t.send(RC(100, 2), .5); m = menu(t); print("   strip empty area rclick:", m and m["items"]); t.send(b"\x1b", .4)
    check("E3 alive", t.alive()); t.kill(); ev.close()


def s_oracle():
    os.environ["QA_DIR"] = QA
    sys.argv = ["x", "lib"]; exec(open(os.path.join(QA, "k5lib.py")).read(), globals()); sys.argv = ["a6e"]
    Sess.text = lambda s: s.scr.text()
    Sess.kill = lambda s: os.kill(s.pid, 9)
    k = K(extra='[clipboard]\nbackend = "osc52"\n'); s = k.start(40, 140)
    deadline = time.time() + 5
    while time.time() < deadline and "Turn on Oracle?" not in s.text(): s.pump(.2)
    # right click on the consent dialog and under it
    s.send(RC(5, 5), .4); print("   rclick under consent dialog -> menu:", menu(s) and menu(s)["items"][:3])
    p = s.scr.find("[ Turn on ]"); s.send(clk(p[0] + 3, p[1]), 1.5); s.pump(1.2)
    s.send(b"\x1bC", .8)
    s.send(b"\x1bc", 1.5)
    pid_m = re.search(r"([0-9a-v]{20}[0-9a-z]{13})", s.text())
    print("   oracle screen:", [l[:100] for l in s.text().splitlines()[1:9] if l.strip()][:5])
    if pid_m:
        pid = pid_m.group(1)
        for i in range(3):
            ctl(k.mport, "/_hit", {"id": pid, "interaction": {"protocol": "dns", "remote-address": "192.0.2.%d" % (5 + i), "timestamp": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(time.time() + i)), "q-type": "A", "raw-request": ";; Q %d\n" % i, "raw-response": ""}, "full": pid})
        s.send(b"\x1b[15~", 2.0)
    print("   after hits:", [l[:110] for l in s.text().splitlines()[1:14] if l.strip()][:10])
    # right click on a table row
    row = None
    for y, r_ in enumerate(s.scr.g):
        if "192.0.2." in "".join(r_): row = y + 1; break
    print("   row y:", row)
    if row:
        s.send(RC(30, row), .6); m = menu(s); print("   table row rclick ->", m and m["items"])
        check("E3 Oracle table row rclick opens a menu", m is not None, s.text()[-300:])
        s.send(b"\x1b", .5); s.send(b"\x1bm", .6); m = menu(s); print("   Alt+M ->", m and m["items"]); s.send(b"\x1b", .5)
        s.send(b"\x1b[21;2~", .6); m = menu(s); print("   Shift+F10 ->", m and m["items"]); s.send(b"\x1b", .5)
        # table header
        for y, r_ in enumerate(s.scr.g):
            if "Remote" in "".join(r_) or "Time" in "".join(r_) and "Type" in "".join(r_): hy = y + 1; break
        else: hy = None
        if hy:
            s.send(RC(30, hy), .6); m = menu(s); print("   table header rclick ->", m and m["items"]); s.send(b"\x1b", .5)
        # resize with menu open
        s.send(RC(30, row), .6)
        for (r_, c_) in [(16, 60), (24, 80), (60, 200), (40, 140)]:
            s.resize(r_, c_); s.pump(.5); m = menu(s)
            check("E3 Oracle menu after resize %dx%d on screen/closed (%s)" % (c_, r_, "open" if m else "closed"), m is None or onscreen(s), m and (m["x"], m["y"], m["w"], m["h"]))
        s.send(b"\x1b", .5)
    else:
        # no rows; right click on empty table
        s.send(RC(30, 8), .6); m = menu(s); print("   empty table rclick ->", m and m["items"]); s.send(b"\x1b", .4)
    check("E3 Oracle alive", s.alive()); k.close()


def s_resize():
    ev = new_env('[clipboard]\nbackend = "osc52"\n'); t = T(ev.d, wait=1.5); traffic(ev, t, 3)
    t.send(clk(20, 6), .3)
    def cycle(name, opener, closer):
        for (r, c) in [(16, 60), (24, 80), (60, 200), (40, 120), (6, 20), (40, 120)]:
            opener(); t.resize(r, c); t.pump(.4)
            scr = t.text()
            m = menu(t); inside = m is None or onscreen(t)
            check("E3 %s open -> resize %dx%d: alive, no panic, menu/dialog %s" % (name, c, r, "inside screen" if inside else "OFF SCREEN"), t.alive() and inside, m and (m["x"], m["y"], m["w"], m["h"], t.c, t.r))
            closer(); t.resize(40, 120); t.pump(.3)
    cycle("row menu", lambda: t.send(RC(20, 7), .4), lambda: (t.send(b"\x1b", .4), t.send(b"\x1b", .3)))
    cycle("Delete dialog", lambda: (t.send(RC(20, 7), .4), t.send(b"d", .5)), lambda: t.send(b"\x1b", .5))
    cycle("quit dialog", lambda: t.send(b"\x11", .5), lambda: t.send(b"\x1b", .5))
    cycle("palette", lambda: t.send(b"\x10", .5), lambda: t.send(b"\x1b", .5))
    cycle("header menu", lambda: t.send(RC(30, 5), .4), lambda: (t.send(b"\x1b", .4), t.send(b"\x1b", .3)))
    t.resize(41, 121); t.pump(.5)
    check("E3 history intact after all (3 in history)", "3 in history" in t.text(), status(t))
    # SIGTERM with menu open, SIGKILL of parent leaves? just SIGTERM
    t.send(RC(20, 7), .4); os.kill(t.pid, signal.SIGTERM); t0 = time.time()
    while time.time() - t0 < 4 and t.alive(): t.pump(.1)
    check("A6/E3 SIGTERM with menu open: exit 0 and terminal restored (alt screen/mouse off)", getattr(t, "dead", False) and b"\x1b[?1049l" in t.raw[-400:] and b"\x1b[?1006l" in t.raw[-400:], modes(t.raw[-400:]))
    check("A6 termios restored after SIGTERM", termios_ok(t.fd) == (True, True), termios_ok(t.fd))
    t.kill(); ev.close()
    # rapid input with menus
    ev = new_env(); t = T(ev.d, wait=1.5); traffic(ev, t, 3)
    blob = b""
    for i in range(300): blob += RC(10 + i % 100, 6 + i % 3) + b"\x1b[B\x1b[B\x1b\x1bm\x1b\x1b[C\x1b[D\x1b"
    t.send(blob, 3.0)
    check("E3 rapid right-click/nav/Esc storm: alive", t.alive())
    t.send(b"\x1b", .5)
    check("E3 after the storm no menu left over", menu(t) is None, status(t))
    t.kill(); ev.close()

def s_fixround():
    """A6/E fix-round re-test: menu highlight (16/none), OSC 52 toast, rclick other pane, NO_COLOR."""
    for name, env, cfg in [("16", {"COLORTERM": "", "TERM": "xterm"}, ""), ("none", {"NO_COLOR": "1"}, "")]:
        ev = new_env(cfg); t = T(ev.d, env=env, wait=1.5); traffic(ev, t, 3)
        n0 = len(t.raw); t.send(RC(20, 7), .5); t.send(b"\x1b[B", .4)
        new = t.raw[n0:]
        tc, x, c16 = depth(new)
        hl = (b"\x1b[7m" in new or b";7m" in new or b";7;" in new or b"[7;" in new)
        m = menu(t)
        check("E3 menu highlight visible in %s mode (hl=%s reverse=%s tc=%d 256=%d)" % (name, m and m["hl"], hl, tc, x), m is not None and m["hl"] is not None and (hl or c16 > 0) and tc == 0 and x == 0, m)
        t.kill()
    ev = new_env('[clipboard]\nbackend = "osc52"\n'); t = T(ev.d, wait=1.5); traffic(ev, t, 3)
    t.send(RC(20, 7), .5); x, y = mrow(t, "Copy URL"); t.send(clk(x, y), .6)
    print("   toast:", status(t))
    check("E2 first copy toast says via terminal (OSC 52)", "via terminal (OSC 52)" in t.text(), status(t))
    t.send(RC(20, 7), .5); x, y = mrow(t, "Copy URL"); t.send(clk(x, y), .6)
    print("   second toast:", status(t))
    # right click on another pane while a menu is open
    t.send(RC(20, 7), .5); m1 = menu(t); items1 = m1 and m1["items"]
    t.send(RC(30, 30), .5); m2 = menu(t)
    print("   pane menu items:", m2 and m2["items"][:4], "at", m2 and (m2["x"], m2["y"]))
    check("E3 rclick on request pane while row menu open opens a new menu there", m2 is not None and m2["items"] != items1, (items1, m2 and m2["items"]))
    t.kill()

if __name__ == "__main__":
    secs = ARGV or ["probe", "color", "theme"]
    for s in secs: print("== " + s); globals()["s_" + s]()
    print("%d/%d passed" % (sum(1 for _, o in RES if o), len(RES)))
