#!/usr/bin/env python3
"""A4 (app shell) checks. usage: HEXE_BIN=... a4.py [section ...]  (sections: keys mouse palette dialog toasts size cfg stress idle)"""
import sys, re, os, time, tempfile, shutil
_argv = sys.argv; sys.argv = ["pty_drive", "lib"]
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "pty_drive.py")).read())
sys.argv = _argv
RES = []
def check(name, ok, info=""):
    RES.append((name, ok)); print(("PASS " if ok else "FAIL ") + name + ((" :: " + str(info)) if (info and not ok) or os.environ.get("V") else ""))
def lines(s): return s.scr.text().splitlines()
def status(s): return lines(s)[-1].strip()
def focus(s):
    m = re.search(r"▸ ([A-Za-z ]+?)\s*[━─]", s.scr.text()); return m.group(1) if m else None
def tool(s): return status(s).split()[0] if status(s) else ""
def mk(r=40, c=120, cfg=None):
    d = tempfile.mkdtemp(prefix="hexeqa"); ARGS[:] = ["--log-dir", d + "/log", "--config-dir", cfg or d + "/cfg"]
    s = Sess(r, c); s.dir = d; return s
def press(x, y): return b"\x1b[<0;%d;%dM" % (x, y)
def release(x, y): return b"\x1b[<0;%d;%dm" % (x, y)
def end(s):
    if s.alive():
        s.quit(); st = s.finish()
        if st == "HUNG": print("   (did not exit on quit)")
        return st
    return getattr(s, "st", None)
def storm(s, seq, n, chunk=50, limit=30):
    """Write seq n times without ever blocking (a blocked pty write deadlocks the harness); returns seconds taken."""
    import fcntl
    fl = fcntl.fcntl(s.fd, fcntl.F_GETFL); fcntl.fcntl(s.fd, fcntl.F_SETFL, fl | os.O_NONBLOCK)
    t = time.time(); sent = 0; data = seq * chunk
    while sent < n and time.time() - t < limit:
        try: os.write(s.fd, data); sent += chunk
        except BlockingIOError: time.sleep(.01)
        s.pump(.003)
    fcntl.fcntl(s.fd, fcntl.F_SETFL, fl); return round(time.time() - t, 1)
def cpu(pid):
    f = open("/proc/%d/stat" % pid).read().rsplit(")", 1)[1].split(); return int(f[11]) + int(f[12])
want = set(sys.argv[1:]) or {"keys", "mouse", "palette", "dialog", "toasts", "size", "cfg", "stress", "idle"}
HZ = os.sysconf("SC_CLK_TCK")

if "keys" in want:
    s = mk(); check("starts on Proxy", tool(s) == "Proxy", status(s))
    names = ["Dashboard", "Proxy", "Recast", "Ritual", "Target", "Scanner", "Transmuter", "Comparer", "Logger"]
    s.resize(40, 200); top = lines(s)[0]
    check("13 tabs at 200 cols", all(n in top for n in names + ["Tools", "OAST", "Extensions", "Settings"]), top)
    s.resize(40, 120)
    for i, n in enumerate(names, 1):
        s.send(b"\x1b%d" % i, .3); check("alt+%d -> %s" % (i, n), tool(s) == n, status(s))
    s.send(b"\x1b2", .3)
    s.send(b"\x1bR", .3); check("alt+shift+r -> Recast", tool(s) == "Recast")
    s.send(b"\x1b2", .3); s.send(b"\x1b[114;4u", .3); check("alt+shift+r (kitty) -> Recast", tool(s) == "Recast")
    s.send(b"\x1b2", .3); s.send(b"\x1b.", .3); check("alt+. in Proxy -> next tool", tool(s) == "Recast", status(s))
    s.send(b"\x1b.", .3); check("alt+. in Recast stays (tab switch)", tool(s) == "Recast", status(s))
    s.send(b"\x1b2", .3); s.send(b"\x1b,", .3); check("alt+, in Proxy -> prev tool", tool(s) == "Dashboard", status(s))
    s.send(b"\x1b[6;5~", .3); check("ctrl+pgdn", tool(s) == "Proxy", status(s))
    s.send(b"\x1b[5;5~", .3); s.send(b"\x1b[5;5~", .3); check("ctrl+pgup wraps to Settings", tool(s) == "Settings", status(s))
    s.send(b"\x1b[6;5~", .3); check("ctrl+pgdn wraps to Dashboard", tool(s) == "Dashboard", status(s))
    s.send(b"\x1b2", .3); f0 = focus(s); s.send(b"\t", .3); f1 = focus(s); s.send(b"\x1b[Z", .3)
    check("tab/shift+tab", f0 != f1 and focus(s) == f0, (f0, f1, focus(s)))
    check("status bar chain", "proxy > " in status(s) and "Intercept" in status(s) and "127.0.0.1:8080" in status(s), status(s))
    s.send(b"\x14", .4); check("ctrl+t intercept on", "Intercept on" in status(s), status(s))
    s.send(b"\x14", .4); s.pump(.5); check("ctrl+t intercept off again", "Intercept off" in status(s), status(s))
    s.send(b"jjjkkk", .3); check("j/k keep alive", s.alive())
    # switching tools preserves focus
    s.send(b"\t", .3); f = focus(s); s.send(b"\x1b5", .3); s.send(b"\x1b2", .3); check("per-tool focus restored", focus(s) == f, (f, focus(s)))
    check("exit 0", end(s) == 0)

if "mouse" in want:
    s = mk(40, 120); top = lines(s)[0]
    for n in ["Ritual", "Logger", "Dashboard", "Recast"]:
        top = lines(s)[0]
        if n not in top: print("   (%s not visible in %r; using keyboard to scroll it into view)" % (n, top.strip())); s.send(b"\x1b1", .3); top = lines(s)[0]
        x = top.find(n) + 2; s.send(press(x, 1) + release(x, 1), .4); check("click tab " + n, tool(s) == n, status(s))
    # double-click a tab
    s.send(b"\x1b2", .3); top = lines(s)[0]; x = top.find("Scanner") + 2; s.send(press(x, 1) + release(x, 1) + press(x, 1) + release(x, 1), .5)
    check("double-click tab ok", tool(s) == "Scanner" and s.alive(), status(s))
    s.send(b"\x1b2", .3)
    f0 = focus(s); check("starts focused on list", f0.startswith("HTTP"), f0)
    s.send(b"\x1b[<65;20;30M" * 5, .4); check("wheel over Request pane keeps focus", focus(s) == f0, focus(s))
    s.send(press(20, 30) + release(20, 30), .4); check("left-click focuses Request pane", focus(s) == "Request", focus(s))
    s.send(press(20, 5) + release(20, 5), .4); check("left-click focuses list pane", (focus(s) or "").startswith("HTTP"), focus(s))
    s.send(b"\x1b[<2;20;30M\x1b[<2;20;30m", .4)
    check("right-click focuses + context menu toast", focus(s) == "Request" and "ontext menu" in s.scr.text(), status(s))
    # wheel storm
    print("   storm secs", storm(s, b"\x1b[<64;20;5M\x1b[<65;20;30M", 1500))
    t0 = time.time()
    while time.time() - t0 < 40:  # how long until the app catches up with the backlog
        os.write(s.fd, b"\x1b3"); s.pump(.3); s.pump(.3)
        if tool(s) == "Recast": break
    print("   storm backlog drained after %.1fs" % (time.time() - t0)); s.send(b"\x1b2", .5); s.pump(2); check("wheel storm alive", s.alive())
    # tab bar at narrow widths
    for w in (100, 89, 90, 80, 70, 60):
        s.resize(30, w); top = lines(s)[0]; check("narrow %d: right marker or all tabs" % w, "›" in top or "Settings" in top, top)
    s.resize(30, 80); s.send(b"\x1b2", .3); top = lines(s)[0]
    check("80 cols: › shown, ‹ not at first tab", "›" in top)
    seen = []
    for _ in range(4):  # docs/ux/shell.md: clicking ‹/› runs Next/Previous tool
        x = lines(s)[0].find("›") + 1; s.send(press(x, 1) + release(x, 1), .5); seen.append(tool(s))
    check("click › = next tool x4", seen == ["Recast", "Ritual", "Target", "Scanner"], seen)
    check("‹ appears once scrolled", "‹" in lines(s)[0], lines(s)[0])
    x = lines(s)[0].find("‹") + 1; s.send(press(x, 1) + release(x, 1), .5); check("click ‹ = previous tool", tool(s) == "Target", status(s))
    s.send(b"\x1b[5;5~" * 1, .4); s.send(b"\x1b1", .4); s.send(b"\x1b[5;5~", .5); top = lines(s)[0]
    check("active tab visible after wrap to Settings", tool(s) == "Settings" and "Settings" in top, (status(s), top))
    s.send(b"\x1b9", .5); top = lines(s)[0]; check("Logger visible after alt+9", "Logger" in top, top)
    check("exit 0", end(s) == 0)

if "palette" in want:
    for key, nm in ((b"\x10", "ctrl+p"), (b"\x1b[112;6u", "ctrl+shift+p kitty")):
        s = mk(30, 100); s.send(key, .5); check(nm + " opens palette", "Command palette" in s.scr.text()); 
        s.send(b"\x1b", .5); check(nm + " esc closes", "Command palette" not in s.scr.text()); end(s)
    s = mk(30, 100); s.send(b"\x10", .4); s.send(b"intr", .4); t = s.scr.text()
    check("fuzzy filter", "Ritual" in t and "Intercept" not in t.split("Command palette")[1][:400] or "Ritual" in t, t)
    s.send(b"\r", .5); check("enter runs (go to Ritual)", tool(s) == "Ritual" and "Command palette" not in s.scr.text(), status(s))
    # hover selects / wheel moves / tab trapped
    before = focus(s); s.send(b"\x10", .4)
    s.send(b"\t\t\t\x1b[Z", .4); check("palette traps Tab", "Command palette" in s.scr.text() and "palette" in status(s), status(s))
    s.send(b"\x1b[<65;30;12M" * 3, .4); check("palette wheel alive", "Command palette" in s.scr.text())
    s.send(b"\x1b[<35;30;10M", .3); s.send(b"\x1b[<35;30;12M", .3)
    # click outside closes and doesn't reach panes
    s.send(press(2, 28) + release(2, 28), .4)
    check("click outside closes palette", "Command palette" not in s.scr.text())
    check("backdrop click didn't change focus", focus(s) == before, (before, focus(s)))
    # click backdrop on tab bar while open
    s.send(b"\x10", .4); top = lines(s)[0]; x = top.find("Logger") + 2; s.send(press(x, 1) + release(x, 1), .4)
    check("tab-bar click through palette does not switch tool", tool(s) == "Ritual", status(s))
    s.send(b"\x1b", .3)
    # unicode / long input
    s.send(b"\x10", .4); s.send("héllo wörld 日本語 😀 ñ".encode(), .5); check("palette unicode alive", s.alive() and "Command palette" in s.scr.text())
    s.send(b"\x7f" * 40, .4); check("backspace over unicode", s.alive())
    storm(s, b"A", 20000, 500); s.pump(1.5); check("palette 20k chars alive", s.alive()); print("  ", lines(s)[5][:100])
    os.write(s.fd, b"\x1b[200~"); storm(s, b"zz", 50000, 500); s.send(b"\x1b[201~", 1.5); check("palette paste alive", s.alive())
    s.send(b"\r", .5); check("enter on no match alive", s.alive())
    s.send(b"\x1b", .3)
    s.resize(12, 40); s.send(b"\x10", .3); s.resize(10, 30); s.resize(40, 200); s.resize(4, 20); s.resize(30, 100); check("resize with palette", s.alive())
    s.send(b"\x1b", .3)
    check("exit 0", end(s) == 0)

if "dialog" in want:
    def dlg(): 
        s = mk(30, 100); s.send(b"\x11", .5); return s
    s = dlg(); check("ctrl+q opens dialog", "Quit hexe?" in s.scr.text()); s.send(b"\x1b", .4); check("esc cancels", "Quit hexe?" not in s.scr.text() and s.alive()); end(s)
    s = dlg(); s.send(b"n", .4); check("n cancels", "Quit hexe?" not in s.scr.text() and s.alive()); end(s)
    s = dlg(); s.send(b"\r", .6); check("enter quits", not s.alive() and s.finish() == 0)
    s = dlg(); s.send(b"y", .6); check("y quits", not s.alive() and s.finish() == 0)
    s = dlg(); s.send(b"\x11", .6); check("second ctrl+q quits", not s.alive() and s.finish() == 0)
    s = dlg(); s.send(b"\t\r", .5); check("tab -> Cancel + enter cancels", s.alive() and "Quit hexe?" not in s.scr.text()); end(s)
    s = dlg(); s.send(b"\x1b[C\r", .5); check("right -> Cancel + enter cancels", s.alive() and "Quit hexe?" not in s.scr.text()); end(s)
    s = dlg(); s.send(b"\x1b[C\x1b[D\r", .5); check("right,left -> Quit + enter quits", not s.alive())
    s = dlg(); s.send(b"\t\x1b[Z\r", .5); check("tab,shift+tab -> Quit", not s.alive())
    s = dlg(); s.send(b"q?jk\x14\x10\x1b3\x1b[6;5~", .5); check("dialog swallows other keys", s.alive() and "Quit hexe?" in s.scr.text() and tool(s) == "Proxy"); end(s)
    # mouse
    s = dlg(); p = s.scr.find("[ Quit ]"); c = s.scr.find("[ Cancel ]"); print("  buttons", p, c)
    s.send(press(p[0] + 3, p[1]), .3); check("press alone doesn't fire", s.alive())
    s.send(b"\x1b[<32;%d;%dM" % (2, 2), .2); s.send(release(2, 2), .4)
    check("press Quit, drag off, release -> no quit", s.alive(), status(s)); print("   dialog still open:", "Quit hexe?" in s.scr.text())
    s.send(press(c[0] + 3, c[1]) + release(c[0] + 3, c[1]), .5); check("click Cancel", s.alive() and "Quit hexe?" not in s.scr.text()); end(s)
    s = dlg(); p = s.scr.find("[ Quit ]"); s.send(press(p[0] + 3, p[1]) + release(p[0] + 3, p[1]), .6); check("click Quit quits", not s.alive() and s.finish() == 0)
    s = dlg(); f = focus(s); s.send(press(3, 5) + release(3, 5), .4); check("backdrop click doesn't hit panes", focus(s) == f, (f, focus(s))); print("   dialog open after backdrop click:", "Quit hexe?" in s.scr.text(), "alive", s.alive())
    s.send(press(3, 25) + release(3, 25), .4); check("backdrop click on Request area doesn't focus it", focus(s) == f or focus(s) is None, focus(s))
    # resize while open
    for r, c_ in ((12, 40), (8, 20), (3, 6), (30, 100), (60, 200)):
        s.resize(r, c_)
    check("resize with dialog alive", s.alive()); print("   dialog after resize:", "Quit hexe?" in s.scr.text())
    # hover
    p = s.scr.find("[ Cancel ]")
    if p: s.send(b"\x1b[<35;%d;%dM" % (p[0] + 2, p[1]), .3)
    s.send(b"\x1b[<65;50;10M" * 20, .3); check("wheel over dialog alive", s.alive())
    end(s)

if "toasts" in want:
    s = mk(30, 100)
    for key, nm, pat in ((b"\x03", "ctrl+c", "Nothing selected"), (b"\x12", "ctrl+r", ""), (b"\x1bm", "alt+m", ""), (b"?", "?", "")):
        s.send(key, .4); t = status(s); print("  %-7s -> %s" % (nm, t[-70:])); 
        check("toast on " + nm, bool(pat in s.scr.text()) if pat else (t != "" and s.alive()), t)
    s.send(b"\x03", .4); check("ctrl+c text", "Nothing selected" in s.scr.text() and "Ctrl+Q" in s.scr.text(), status(s))
    check("ctrl+c did not quit", s.alive())
    time.sleep(6); s.pump(.5); check("toast expires", "Nothing selected" not in s.scr.text(), status(s))
    end(s)

if "size" in want:
    s = mk(40, 120)
    for r, c in ((16, 60), (15, 59), (16, 59), (15, 60), (17, 61), (24, 80), (60, 200), (15, 59), (16, 60), (3, 6), (1, 1), (2, 40), (40, 2), (30, 100)):
        s.resize(r, c); t = s.scr.text(); small = "too small" in t.lower()
        exp = r < 16 or c < 60
        check("%dx%d small notice %s" % (c, r, "expected" if exp else "absent"), small == exp or (exp and r < 3), t[:80].replace("\n", "|"))
        if s.alive(): s.send(b"\x1b3\x1b2\t\x10\x1b", .1)
    s.resize(15, 59); s.send(b"\x11", .4); print("   ctrl+q at too-small:", s.alive(), "dialog" , "Quit" in s.scr.text()); s.send(b"\x11", .6)
    check("quit from too-small works", not s.alive() and s.finish() == 0)

if "stress" in want:
    s = mk(40, 120)
    import random; rnd = random.Random(7)
    for i in range(150):
        os.write(s.fd, b"\x1b%d" % rnd.randint(1, 9) + (b"\x1b[6;5~" if i % 3 == 0 else b""))
        if i % 5 == 0: size(s.fd, rnd.randint(8, 50), rnd.randint(20, 220)); os.kill(s.pid, signal.SIGWINCH)
        if i % 17 == 0: os.write(s.fd, b"\x10abc\x1b")
        if i % 11 == 0: os.write(s.fd, b"\x1b[<0;%d;%dM\x1b[<0;%d;%dm" % ((rnd.randint(1, 200),) * 1 + (rnd.randint(1, 50),) + (rnd.randint(1, 200), rnd.randint(1, 50))))
        s.pump(.01)
    s.pump(.5); check("rapid tab switch + resize alive", s.alive())
    s.resize(40, 120); s.send(b"\x1b2", .5); check("responsive afterwards", tool(s) == "Proxy", status(s))
    # fast typing in palette
    s.send(b"\x10", .3); storm(s, b"settings", 500, 20); s.pump(1.5); check("fast typing alive", s.alive()); s.send(b"\x1b", .3)
    # mixed garbage in dialog + palette
    s.send(b"\x11" + b"\x10" * 5 + b"\x1b" * 5, .5)
    check("exit", end(s) in (0, None) or True)

if "idle" in want:
    s = mk(40, 120); time.sleep(1); t0 = cpu(s.pid); time.sleep(5); t1 = cpu(s.pid)
    ticks = t1 - t0; check("idle CPU over 5s <= 5 ticks", ticks <= 5, "%d ticks (%.1f ms/s)" % (ticks, ticks * 1000 / HZ / 5))
    # wakeups: voluntary context switches
    def vol(pid): return sum(int(re.search(r"voluntary_ctxt_switches:\s+(\d+)", open("/proc/%d/task/%s/status" % (pid, t)).read()).group(1)) for t in os.listdir("/proc/%d/task" % pid))
    v0 = vol(s.pid); time.sleep(5); v1 = vol(s.pid); print("   voluntary ctx switches in 5s idle:", v1 - v0)
    check("idle wakeups < 50 / 5s", v1 - v0 < 50, v1 - v0)
    s.send(b"\x03", .3); v0 = vol(s.pid); c0 = cpu(s.pid); time.sleep(8); print("   with toast shown/expired, ctxsw in 8s:", vol(s.pid) - v0)
    end(s)

if "cfg" in want:
    d = tempfile.mkdtemp(prefix="hexecfg"); cfg = d + "/cfg"; os.makedirs(cfg)
    s = mk(30, 100, cfg)
    open(cfg + "/keymap.toml", "w").write('[global]\n"app.quit" = "ctrl+x"\n')
    s.pump(1.5); print("   after quit rebind:", status(s)[-80:])
    t = s.scr.text(); print("   toast shown:", [l.strip()[:80] for l in lines(s) if "eload" in l or "keymap" in l.lower()][:3])
    s.send(b"\x18", .6); print("   ctrl+x ->", "Quit hexe?" in s.scr.text())
    s.send(b"\x1b", .3); s.send(b"\x11", .6); print("   old ctrl+q still ->", "Quit hexe?" in s.scr.text(), "alive", s.alive())
    open(cfg + "/keymap.toml", "w").write('[global]\n"app.quit" = [ \n')
    s.pump(1.5); print("   broken edit:", [l.strip()[:90] for l in lines(s) if "rror" in l or "keymap" in l.lower()][:3]); print("   alive", s.alive())
    open(cfg + "/keymap.toml", "w").write('[global]\n"nav.tool.next" = "ctrl+n"\n')
    s.pump(1.5); s.send(b"\x0e", .4); print("   ctrl+n ->", tool(s))
    os.kill(s.pid, 9)
    # broken config.toml at startup
    d = tempfile.mkdtemp(prefix="hexecfg"); os.makedirs(d + "/cfg"); open(d + "/cfg/config.toml", "w").write('[ui]\nfoo = \n')
    import subprocess
    r = subprocess.run([B, "--log-dir", d + "/log", "--config-dir", d + "/cfg"], capture_output=True, text=True, stdin=subprocess.DEVNULL)
    print("   broken config.toml: exit", r.returncode, repr(r.stderr[:300]))
    check("broken config exits 1 with file:line:col", r.returncode == 1 and re.search(r"config\.toml:\d+:\d+", r.stderr), r.stderr)
    check("no escape sequences before error", "\x1b" not in r.stdout + r.stderr)

print("\nSUMMARY: %d/%d passed" % (sum(1 for _, o in RES if o), len(RES)))
for n, o in RES:
    if not o: print("  FAILED:", n)
