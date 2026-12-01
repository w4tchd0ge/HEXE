#!/usr/bin/env python3
"""Drive hexe in a pty. usage: pty_drive.py SCENARIO"""
import os, pty, sys, time, select, fcntl, termios, struct, signal, re
B = os.environ.get("HEXE_BIN") or os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "target", "debug", "hexe")
ARGS = []  # extra argv (e.g. --log-dir/--config-dir), set by scenarios
def run(env=None):
    pid, fd = pty.fork()
    if pid == 0:
        e = dict(os.environ, TERM="xterm-256color"); e.update(env or {})
        os.execve(B, [B] + ARGS, e)
    return pid, fd
def size(fd, r, c):
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", r, c, 0, 0))
def drain(fd, t=0.5):
    out = b""; end = time.time() + t
    while time.time() < end:
        if select.select([fd], [], [], 0.05)[0]:
            try: d = os.read(fd, 65536)
            except OSError: break
            if not d: break
            out += d
    return out
def txt(b):
    s = b.decode("utf8", "replace")
    s = re.sub(r"\x1b\[[0-9;?<>=]*[ -/]*[@-~]", " ", s)
    return re.sub(r"\s+", " ", s)
def modes(b):
    s = b.decode("utf8", "replace")
    return re.findall(r"\x1b\[\?[0-9;]*[hl]|\x1b\[[<>=][0-9;]*u", s)
def wait(pid, t=3):
    end = time.time() + t
    while time.time() < end:
        p, st = os.waitpid(pid, os.WNOHANG)
        if p: return st
        time.sleep(0.05)
    os.kill(pid, 9); os.waitpid(pid, 0); return "HUNG"
def termios_ok(fd):
    a = termios.tcgetattr(fd)[3]
    return bool(a & termios.ICANON), bool(a & termios.ECHO)
sc = sys.argv[1]
if sc == "basic":
    pid, fd = run(); size(fd, 40, 120); os.kill(pid, signal.SIGWINCH)
    o = drain(fd, 1); print("INIT:", txt(o)[-400:]); print("modes", modes(o))
    for name, seq in [("click", b"\x1b[<0;10;10M\x1b[<0;10;10m"), ("scroll", b"\x1b[<64;10;10M"), ("move", b"\x1b[<35;12;12M"),
                      ("focusin", b"\x1b[I"), ("focusout", b"\x1b[O"), ("paste", b"\x1b[200~hello world\x1b[201~"), ("key x", b"x")]:
        os.write(fd, seq); print(name, "->", txt(drain(fd, .4))[-200:])
    for r, c in [(24,80),(8,20),(3,6),(1,1),(2,2),(80,300),(40,120)]:
        size(fd, r, c); os.kill(pid, signal.SIGWINCH); o = drain(fd, .4); print("RESIZE", r, c, "->", txt(o)[-200:])
    os.write(fd, b"q"); o = drain(fd, .8); print("exit:", wait(pid)); print("modes", modes(o))
elif sc in ("q", "ctrlq", "term", "int", "panic", "taskpanic", "ctrlc"):
    pid, fd = run({"HEXE_TEST_PANIC": "1"} if sc == "panic" else {"HEXE_TEST_TASK_PANIC": "1"} if sc == "taskpanic" else None); size(fd, 30, 100)
    o = drain(fd, 1)
    if sc == "q": os.write(fd, b"q")
    if sc == "ctrlq": os.write(fd, b"\x11"); drain(fd, .4); os.write(fd, b"\r")  # A4: ctrl+q opens confirm dialog; Enter confirms
    if sc == "ctrlc": os.write(fd, b"\x03")
    if sc == "term": os.kill(pid, signal.SIGTERM)
    if sc == "int": os.kill(pid, signal.SIGINT)
    o += drain(fd, 1.0); st = wait(pid)
    print(sc, "status", st, "modes", modes(o)); print("tail:", txt(o)[-300:]); print("canon,echo", termios_ok(fd))
elif sc == "paste":
    pid, fd = run(); size(fd, 30, 100); drain(fd, 1)
    data = b"A" * (5 * 1024 * 1024)
    os.write(fd, b"\x1b[200~"); 
    t = time.time(); sent = 0; o = b""
    while sent < len(data):
        r, w, _ = select.select([fd], [fd], [], 1)
        if r:
            try: o += os.read(fd, 65536)
            except OSError: break
        if w:
            sent += os.write(fd, data[sent:sent+4096])
        if time.time() - t > 60: print("TIMEOUT sent", sent); break
    os.write(fd, b"\x1b[201~"); o += drain(fd, 2); print("sent", sent, "in", time.time()-t); print(txt(o)[-250:])
    os.write(fd, b"q"); drain(fd, .5); print("exit", wait(pid))
elif sc == "rapid":
    pid, fd = run(); size(fd, 30, 100); drain(fd, 1)
    for i in range(20000): os.write(fd, b"\x1b[<35;%d;%dM" % (i % 90 + 1, i % 25 + 1)) if i % 2 else os.write(fd, b"zxcv")
    o = drain(fd, 2); print(txt(o)[-200:]); os.write(fd, b"q"); drain(fd, .5); print("exit", wait(pid))
elif sc == "sigearly":
    # usage: sigearly SIGNAME DELAY_SECONDS
    sg = getattr(signal, sys.argv[2]); d = float(sys.argv[3])
    pid, fd = run(); size(fd, 30, 100); o = drain(fd, d); os.kill(pid, sg)
    st = wait(pid, 4)
    while select.select([fd], [], [], 0.3)[0]:  # read leftovers until EIO
        try: d = os.read(fd, 65536)
        except OSError: break
        if not d: break
        o += d
    print(sys.argv[2], d, "status", st, "modes", modes(o), "canon,echo", termios_ok(fd))

# ---------------- A3 scenarios ----------------
class Screen:
    """Tiny terminal emulator: CUP, SGR ignored, ED/EL, printable text. Enough for ratatui diff output."""
    def __init__(s, r, c): s.resize(r, c)
    def resize(s, r, c): s.r, s.c = r, c; s.g = [[" "] * c for _ in range(r)]; s.y = s.x = 0
    def feed(s, b):
        t = b.decode("utf8", "replace"); i = 0
        while i < len(t):
            ch = t[i]
            if ch == "\x1b":
                m = re.match(r"\x1b\[([0-9;?<>=]*)([ -/]*[@-~])", t[i:])
                if m:
                    p, f = m.group(1), m.group(2)
                    n = [int(x) if x.isdigit() else 0 for x in p.split(";")] if p and p[0] not in "?<>=" else []
                    if f == "H": s.y = max((n[0] if n and n[0] else 1) - 1, 0); s.x = max((n[1] if len(n) > 1 and n[1] else 1) - 1, 0)
                    elif f == "J" and (not n or n[0] in (2, 3)): s.g = [[" "] * s.c for _ in range(s.r)]
                    elif f == "K" and s.y < s.r:
                        for k in range(s.x, s.c): s.g[s.y][k] = " "
                    elif f == "C": s.x += n[0] if n and n[0] else 1
                    i += m.end(); continue
                i += 2; continue
            if ch == "\r": s.x = 0
            elif ch == "\n": s.y += 1
            elif ch >= " ":
                if s.y < s.r and s.x < s.c: s.g[s.y][s.x] = ch
                s.x += 1
            i += 1
    def text(s): return "\n".join("".join(r).rstrip() for r in s.g)
    def find(s, needle):
        for y, r in enumerate(s.g):
            l = "".join(r); k = l.find(needle)
            if k >= 0: return k + 1, y + 1  # 1-based
        return None

class Sess:
    def __init__(s, r=30, c=100):
        if not ARGS:
            import tempfile; d = tempfile.mkdtemp(prefix="hexeqa"); ARGS[:] = ["--log-dir", d + "/log", "--config-dir", d + "/cfg"]
        s.pid, s.fd = run(); s.r, s.c = r, c; size(s.fd, r, c); os.kill(s.pid, signal.SIGWINCH); s.scr = Screen(r, c); s.raw = b""
        s.pump(.3)
        if b"\x1b[?u" in s.raw and not os.environ.get("QA_NO_KBD_REPLY"):  # answer the kitty-protocol + DA1 query like a real terminal
            os.write(s.fd, b"\x1b[?" + os.environ.get("QA_KBD_FLAGS", "0").encode() + b"u\x1b[?62c")
        s.pump(1.0)
    def pump(s, t=.3):
        o = drain(s.fd, t); s.raw += o; s.scr.feed(o); return o
    def send(s, b, t=.25): os.write(s.fd, b); s.pump(t)
    def resize(s, r, c):
        s.r, s.c = r, c; size(s.fd, r, c); os.kill(s.pid, signal.SIGWINCH); s.scr.resize(r, c); s.pump(.4)
    def last(s):
        for l in s.scr.text().splitlines():
            if "ast action" in l or "ast:" in l: return l.strip()
        return None
    def quit(s):
        """A4: ctrl+q opens a confirm dialog; a second ctrl+q confirms."""
        s.send(b"\x11", .3); s.send(b"\x11", .6)
    def alive(s):
        if getattr(s, "dead", False): return False
        p, st = os.waitpid(s.pid, os.WNOHANG)
        if p: s.dead = True; s.st = st
        return not p
    def finish(s):
        if getattr(s, "dead", False): s.raw += drain(s.fd, .3); return s.st
        st = wait(s.pid, 2); s.raw += drain(s.fd, .3) if st != "HUNG" else b""
        return st

def click(x, y, rel=True): return b"\x1b[<0;%d;%dM" % (x, y) + (b"\x1b[<0;%d;%dm" % (x, y) if rel else b"")

if sc == "a3":
    s = Sess(); print(s.scr.text()); print("=" * 40)
    def probe(name, seq, t=.25):
        s.send(seq, t); alive = s.alive()
        shown = [l.strip() for l in s.scr.text().splitlines() if l.strip()]
        print("%-28s alive=%s | %s" % (name, alive, " || ".join(shown)[-170:]))
        return alive
    for n, q in [("bare q", b"q"), ("f1", b"\x1bOP"), ("f1 csi", b"\x1b[11~"), ("?", b"?"), ("alt+.", b"\x1b."), ("alt+. kitty", b"\x1b[46;3u"),
                 ("ctrl+p", b"\x10"), ("ctrl+p kitty", b"\x1b[112;5u"), ("f5", b"\x1b[15~"), ("alt+i", b"\x1bi"), ("alt+i kitty", b"\x1b[105;3u"),
                 ("ctrl+space legacy", b"\x00"), ("ctrl+space kitty", b"\x1b[32;5u"), ("ctrl+shift+. kitty", b"\x1b[46;6u"), ("ctrl+shift+p kitty", b"\x1b[112;6u"),
                 ("ctrl+i legacy(tab)", b"\t"), ("ctrl+i kitty", b"\x1b[105;5u"), ("ctrl+r", b"\x12"), ("ctrl+t", b"\x14"), ("ctrl+f", b"\x06"), ("ctrl+d", b"\x04"),
                 ("paste", b"\x1b[200~hello\x1b[201~"), ("paste empty", b"\x1b[200~\x1b[201~"), ("paste utf8", "\x1b[200~héé€\x1b[201~".encode()),
                 ("unknown csi-u", b"\x1b[1114112;5u"), ("csi-u huge cp", b"\x1b[99999999999;5u"), ("csi-u surrogate", b"\x1b[55296;1u"),
                 ("csi-u mod 0", b"\x1b[97;0u"), ("csi-u mod big", b"\x1b[97;65535u"), ("csi-u release", b"\x1b[97;1:3u"),
                 ("partial esc [", b"\x1b["), ("then x", b"x"), ("garbage CSI", b"\x1b[;;;;;;;;;;;;;;;;;;;;;;;;;;;;;;;;;;;z"), ("lone esc", b"\x1b"),
                 ("invalid utf8", b"\xff\xfe\xc3"), ("nul/ctrl", b"\x01\x02\x03"), ("ctrl+c", b"\x03")]:
        if not probe(n, q): print("EXITED at", n); break
    print("=" * 40, "mouse")
    if s.alive():
        mx = [("click", click(10, 10)), ("right", b"\x1b[<2;11;11M\x1b[<2;11;11m"), ("wheel up", b"\x1b[<64;5;5M"), ("wheel down", b"\x1b[<65;5;5M"),
              ("wheel left", b"\x1b[<66;5;5M"), ("wheel right", b"\x1b[<67;5;5M"), ("middle", b"\x1b[<1;5;5M\x1b[<1;5;5m"),
              ("drag", b"\x1b[<0;5;5M\x1b[<32;8;7M\x1b[<32;9;7M\x1b[<0;9;7m"), ("col 9999", b"\x1b[<0;9999;9999M\x1b[<0;9999;9999m"),
              ("col 65535", b"\x1b[<0;65535;1M\x1b[<0;65535;1m"), ("col 70000", b"\x1b[<0;70000;1M\x1b[<0;70000;1m"), ("neg", b"\x1b[<0;-1;3M"), ("col 0", b"\x1b[<0;0;0M\x1b[<0;0;0m"), ("huge btn", b"\x1b[<999999;3;3M"), ("truncated mouse", b"\x1b[<0;3"), ("then k", b"k"),
              ("ctrl+click", b"\x1b[<16;4;4M\x1b[<16;4;4m"), ("shift+click", b"\x1b[<4;4;4M\x1b[<4;4;4m")]
        for n, q in mx:
            if not probe(n, q): print("EXITED at", n); break
    st = s.finish() if not s.alive() else None
    if s.alive(): s.quit(); st = s.finish()
    print("exit", st, "modes", modes(s.raw), "canon,echo", termios_ok(s.fd))

elif sc == "clicks":
    s = Sess()
    for gap in (0.0, 0.1, 0.35, 0.39, 0.40, 0.41, 0.45, 0.6):
        out = []
        for i in range(3):
            s.send(click(20, 12), 0.01); s.pump(0); time.sleep(gap); 
            s.pump(0.02); out.append(s.last())
        s.pump(.3); print("gap", gap, [o[-40:] if o else o for o in out]); time.sleep(.5)
    print("-- different cells")
    for a, b in [((20, 12), (21, 12)), ((20, 12), (20, 13))]:
        s.send(click(*a), .02); s.send(click(*b), .1); print(a, b, s.last()); time.sleep(.6)
    print("-- double then drag then click")
    s.send(click(20, 12), .02); s.send(b"\x1b[<0;20;12M\x1b[<32;22;12M\x1b[<0;22;12m", .2); print(s.last()); s.send(click(20, 12), .2); print(s.last())
    s.quit(); print("exit", s.finish())

elif sc == "quitbtn":
    # click Quit; and move it by resize and click old location
    s = Sess(); pos = s.scr.find("Quit ("); print("button at", pos, s.scr.text())
    s.resize(40, 140); pos2 = s.scr.find("Quit ("); print("after resize 40x140 button at", pos2)
    if pos2 and pos2 != pos:
        s.send(click(*pos), .5); print("click old location alive:", s.alive(), s.last())
    else: print("button did not move")
    s.resize(12, 50); pos3 = s.scr.find("Quit ("); print("after 12x50 button at", pos3); print(s.scr.text())
    for p0 in (pos, pos2):
        if p0 and p0 != pos3 and s.alive():
            s.send(click(*p0), .5); print("click stale", p0, "alive:", s.alive(), s.last())
    # click edges of button
    if pos3 and s.alive():
        for dx in (-1,):
            s.send(click(pos3[0] + dx, pos3[1]), .4); print("click just left of text (padding?)", s.alive())
    if s.alive():
        s.send(click(pos3[0] + 3, pos3[1] + 1), .4); print("click below", s.alive())
    if s.alive():
        s.send(b"\x1b[<0;%d;%dM" % (pos3[0] + 3, pos3[1]), .2); s.send(b"\x1b[<0;1;1m", .4); print("press on, release off:", s.alive(), s.last())
    if s.alive():
        s.send(click(pos3[0] + 3, pos3[1]), .8)
    print("alive after button click:", s.alive()); st = s.finish(); print("exit", st, "modes", modes(s.raw), "canon,echo", termios_ok(s.fd))

elif sc == "rapidquit":
    s = Sess(); os.write(s.fd, b"\x11" * 500 + b"\x1b[<0;5;5M" * 50); st = s.finish()
    print("exit", st, "modes", modes(s.raw), "canon,echo", termios_ok(s.fd), "tail", txt(s.raw)[-100:])

elif sc == "tiny":
    s = Sess(); 
    for r, c in [(3, 6), (1, 1), (2, 40), (40, 2), (0, 0), (65535, 65535), (30, 100)]:
        try: size(s.fd, r, c); os.kill(s.pid, signal.SIGWINCH); s.pump(.3); print(r, c, "alive", s.alive())
        except Exception as e: print("err", e)
        if not s.alive(): break
    if s.alive(): s.send(click(1, 1), .2); s.send(click(2, 1), .2); print("alive", s.alive(), s.last()); s.quit()
    print("exit", s.finish(), modes(s.raw), termios_ok(s.fd))

elif sc == "fuzz":
    # usage: fuzz [seed] ; random escape-ish garbage; reports sequences that kill the app
    import random
    seed = int(sys.argv[2]) if len(sys.argv) > 2 else 1; rnd = random.Random(seed)
    toks = [b"\x1b", b"[", b"<", b"M", b"m", b";", b"u", b"~", b"O", b"?", b"0", b"1", b"5", b"9", b"3", b"2", b"\xff", b"\xc3", b"200~", b"201~", b"I", b"R", b"c", b" ", b"\x00", b"99999", b"-"]
    for rnd_i in range(int(os.environ.get("QA_FUZZ_N", "60"))):
        s = Sess(); seq = b"".join(rnd.choice(toks) for _ in range(rnd.randint(1, 14)))
        os.write(s.fd, seq); s.pump(.3)
        if not s.alive():
            print("DIED on", seq, "status", s.finish(), txt(s.raw)[-160:]); continue
        s.quit(); st = s.finish()
        if st != 0: print("nonzero", st, seq)
        if not termios_ok(s.fd)[0]: print("tty broken", seq)
    print("fuzz done")
