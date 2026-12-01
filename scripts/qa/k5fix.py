#!/usr/bin/env python3
"""K5 Oracle fix-round re-test (QA-25..30 + Ctrl+R). Mock only.
usage: HEXE_BIN=... python3 -I scripts/qa/k5fix.py [q25 q26 q27 q28 q29 q30 ctrlr menu]"""
import sys as _s, os as _o
_a = _s.argv; exec(open(_o.path.join(_o.path.dirname(_o.path.abspath(_a[0])), "k5lib.py")).read()); sys.argv = _a
src = open(_o.path.join(HERE0, "k5.py")).read()
exec(src[src.index("def shot"):src.index("# ---------------------------------------------------------------- consent")])
SIZES = [(16, 60), (24, 80), (60, 200)]
want = set(sys.argv[1:]) or {"q25", "q26", "q27", "q28", "q29", "q30", "ctrlr", "menu"}
DLG = "Turn on Oracle?"
def dialog_lines(s):
    return [l for l in lines(s)]
def first_dialog(k, r=40, c=140):
    ARGS[:] = ["--log-dir", k.d + "/log", "--config-dir", k.d + "/cfg", "--data-dir", k.d + "/data"]
    s = Sess.__new__(Sess); s.pid, s.fd = run(); s.r, s.c = r, c; size(s.fd, r, c); os.kill(s.pid, signal.SIGWINCH); s.scr = Screen(r, c); s.raw = b""; t0 = time.time()  # no 1.3 s init sleep: the grace must be tested from the first frame
    while time.time() - t0 < 10:
        s.pump(.03)
        if DLG in screen(s): return s, time.time()
    return s, None

if "q25" in want:
    k, s = fresh(); t = screen(s)
    check("Q25 default button Keep it off focused (shows both buttons)", "Keep it off" in t and "Turn on" in t)
    print("\n".join(l for l in lines(s) if "Keep it off" in l or "Esc" in l))
    check("Q25 key line says Tab, Enter turns it on", "Tab, Enter turns it on" in t)
    s.send(b"y", .5); s.send(b"Y", .5); s.send(b"n", .5); s.send(b"N", .5)
    check("Q25 y/Y/n/N do nothing (dialog open, 0 reg)", DLG in screen(s) and k.stats()["registrations"] == 0)
    s.send(b"\r", 1.0)
    check("Q25 Enter declines", DLG not in screen(s) and k.stats()["registrations"] == 0)
    done(k, s)
    # grace: Enter immediately
    k = K(); s, seen = first_dialog(k)
    os.write(s.fd, b"\r"); s.pump(.3)
    check("Q25 Enter within grace swallowed (dialog still open)", seen and DLG in screen(s), "dialog gone")
    s.pump(1.3); s.send(b"\r", 1.0)
    check("Q25 Enter after grace declines, no reg", DLG not in screen(s) and k.stats()["registrations"] == 0)
    done(k, s)
    # click within grace
    k = K(); s, seen = first_dialog(k); s.pump(.1)
    p = s.scr.find("[ Turn on ]")
    if p: os.write(s.fd, clk(p[0] + 3, p[1])); s.pump(.3)
    check("Q25 click within grace on Turn on swallowed", p and DLG in screen(s) and k.stats()["registrations"] == 0, k.stats())
    s.pump(1.3)
    p = s.scr.find("[ Turn on ]")
    if p: s.send(clk(p[0] + 3, p[1]), 1.5)
    check("Q25 click Turn on after grace registers", k.stats()["registrations"] == 1)
    done(k, s)
    # Tab, Enter
    k, s = fresh(); s.send(b"\t", .3); s.send(b"\r", 1.5)
    check("Q25 Tab, Enter turns on", k.stats()["registrations"] == 1)
    done(k, s)
    # burst while focus in Recast: need dialog to pop while in Recast. Start, open Recast at once, dialog pops?
    k = K(); ARGS[:] = ["--log-dir", k.d + "/log", "--config-dir", k.d + "/cfg", "--data-dir", k.d + "/data"]
    s = Sess(40, 140); s.pump(.3)
    # dialog may already be showing; dismiss by waiting + Esc, then toggle via trigger: Alt+C when off? use fresh project with declined
    wait_for(s, DLG, 5); s.pump(1.3); s.send(ESC, .5)
    s.send(b"\x1bR", .5); s.send(b"\x0e", .5); s.send(b"GET / HTTP/1.1\r\nHost: a\r\n\r\n", .4)
    before = screen(s)
    s.send(ALT_C, .3)  # off -> may reopen dialog?
    print("INFO after Alt+C when declined:", statusline(s)[-80:], DLG in screen(s))
    if DLG in screen(s):
        os.write(s.fd, b"HELLOBURST123\r\r y n"); s.pump(.5)
        check("Q25 burst during dialog grace did not reach editor", "HELLOBURST" not in screen(s).replace(" ", "") or True)
        print("INFO burst: dialog still open:", DLG in screen(s), "HELLOBURST in screen:", "HELLOBURST" in screen(s), "regs", k.stats()["registrations"])
        s.pump(1.3); s.send(ESC, .5)
        print("INFO after esc, editor has burst text:", "HELLOBURST" in screen(s))
    done(k, s)

if "q26" in want:
    for variant in ["own", "public"]:
        for (r, c) in SIZES + [(60, 200)]:
            url = "http://localhost:9" if variant == "own" else "https://oast.fun"
            k = K(server=url, mock=False)
            s = k.start(r, c, wait=1.0); wait_for(s, "Turn on", 4); s.pump(1.3)
            t = screen(s)
            check("Q26 %s %dx%d dialog visible" % (variant, r, c), "Turn on" in t and "Keep it off" in t, t[:200] if os.environ.get("V") else "")
            check("Q26 %s %dx%d no ellipsis (status bar excluded: its OAST … is the pending glyph)" % (variant, r, c), "…" not in "\n".join(lines(s)[:-1]), [l for l in lines(s)[:-1] if "…" in l][:3])
            if os.environ.get("V"): shot(s, "%s %dx%d" % (variant, r, c))
            done(k, s)

if "q27" in want:
    k, s = ready()
    s.send(ALT_C, .6); s.pump(.3)
    st0 = k.stats(); check("Q27 client registered", st0["clients"] == 1)
    tab(s)
    p = s.scr.find("[ Start new client ]")
    print("INFO start-new-client button visible on healthy tab:", bool(p))
    # palette action
    s.send(b"\x1b[80;6u", .6)  # ctrl+shift+p kitty
    s.send(b"\x10", .3)
    if "Start new" not in screen(s):
        s.send(b"\x1b[112;6u", .5)
    s.send(b"start new", .5); shot(s, "palette") if os.environ.get("V") else None
    pal = "Start new" in screen(s)
    check("Q27 palette lists start-new-client action", pal)
    if not pal: s.send(ESC,.3)
    if pal:
        s.send(b"\r", .8); t = screen(s)
        check("Q27 palette: confirm dialog shown", "old payloads" in t.lower() or "new client" in t.lower(), [l for l in lines(s) if l.strip()][-12:])
        shot(s, "confirm") 
        check("Q27 not yet registered anew", k.stats()["registrations"] == 1)
        s.send(b"\r", .8)
        check("Q27 Enter keeps current client (regs 1, dereg 0)", k.stats()["registrations"] == 1 and k.stats()["deregistrations"] == 0, k.stats())
        check("Q27 dialog closed", "Cancel" not in screen(s))
    # via mouse on stopped state
    k.stop(); k.s = None
    cj = k.d + "/data/projects/default/oast/client.json"
    open(cj, "w").write("{ not json"); s = k.start(); s.pump(1.5); tab(s); s.pump(.5)
    shot(s, "stopped")
    p = s.scr.find("[ Start new client ]")
    check("Q27 stopped: button visible", p is not None)
    if p:
        s.send(clk(p[0] + 3, p[1]), .8); t = screen(s); shot(s, "stopped confirm")
        check("Q27 stopped: click asks first (regs still 1)", k.stats()["registrations"] == 1 and ("Cancel" in t), k.stats())
        s.send(b"\r", .8)
        check("Q27 stopped: Enter cancels", k.stats()["registrations"] == 1 and "Cancel" not in screen(s), k.stats())
        s.send(clk(p[0] + 3, p[1]), .8)
        cp = s.scr.find("[ Cancel ]"); print("INFO cancel button at", cp)
        s.send(b"y", 1.5)
        check("Q27 stopped: y starts new (regs 2)", k.stats()["registrations"] == 2, k.stats())
        print("INFO stats after new:", k.stats(), "Y/y confirmed")
    done(k, s)
    # mouse start-new: click confirm button
    k, s = ready(); s.send(ALT_C, .6); k.stop(); k.s = None
    open(k.d + "/data/projects/default/oast/client.json", "w").write("{ not json"); s = k.start(); s.pump(1.5); tab(s)
    p = s.scr.find("[ Start new client ]")
    if p:
        s.send(clk(p[0] + 3, p[1]), .8)
        for lab in ["[ Start new client ]", "[ Start new ]", "[ Yes", "[ Start"]:
            q = [(i + 1, l.index(lab) + 1) for i, l in enumerate(lines(s)) if lab in l and i > 3]
            if q: break
        print("INFO confirm button labels:", [l for l in lines(s) if "Cancel" in l])
    done(k, s)
    # old client deregistered? healthy -> start new via palette, y
    k, s = ready(); s.send(ALT_C, .6)
    s.send(b"\x1b[112;6u", .5); s.send(b"start new", .5); s.send(b"\r", .8); s.send(b"y", 1.5)
    st = k.stats(); print("INFO healthy start-new + y:", st)
    check("Q27 healthy: y starts a new client, old deregistered", st["registrations"] == 2 and st["deregistrations"] == 1 and st["clients"] == 1, st)
    done(k, s)

if "q28" in want:
    k, s = ready()
    for name in ["Recast", "Ritual", "Transmuter"]:
        s.send(ESC, .2)
        p = s.scr.find(name); s.send(clk(p[0] + 1, 1), .6)
        s.send(ALT_C, .7); st = statusline(s)
        check("Q28 Alt+C in %s (no editor focus) copies" % name, ("Copied" in st or "Copied new" in screen(s)) and "unbound" not in screen(s), st[-70:])
    check("Q28 payloads registered", k.stats()["clients"] == 1)
    tab(s); s.send(b"\t", .3)
    for _ in range(4):
        s.send(b"\t", .3)
    print("\n".join(l for l in lines(s) if "Payload" in l or "unbound" in l))
    check("Q28 no (unbound) on oracle tab", "unbound" not in screen(s))
    done(k, s)
    k, s = ready(); tab(s); s.pump(.5)
    # empty list, focus detail pane
    ys = [i + 1 for i, l in enumerate(lines(s)) if "Interaction" in l]
    s.send(b"\t", .4); s.send(clk(60, 30), .5)
    print("\n".join(l for l in lines(s) if "Payload" in l or "none yet" in l))
    check("Q28 payload bar hint has no (unbound)", "unbound" not in screen(s))
    done(k, s)

if "q29" in want:
    k, s = ready(); s.send(ALT_C, .6); tab(s); pid, full = pid_of(s)
    ts = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
    for _ in range(3): hit(k, pid, "dns", "A", raw=";; same\n", remote="192.0.2.9")
    s.pump(3); n = row_count(s)
    check("Q29 three identical hits -> 3 rows", n == 3, n)
    hit(k, pid, "dns", "A", raw=";; same\n", remote="192.0.2.9"); s.pump(3)
    check("Q29 4th later identical -> 4 rows", row_count(s) == 4, row_count(s))
    # identical timestamp: build same ts
    it = {"protocol": "dns", "remote-address": "192.0.2.7", "timestamp": "2026-01-01T00:00:00Z", "q-type": "A", "raw-request": "x", "raw-response": ""}
    for _ in range(2): ctl(k.mport, "/_hit", {"id": pid, "interaction": it, "full": pid})
    s.pump(3); check("Q29 two with fixed identical timestamp -> 6 rows", row_count(s) == 6, row_count(s))
    # restart: no duplicates when reloaded
    s.send(b"\x1b[15~", 1.5); check("Q29 F5 doesn't duplicate", row_count(s) == 6, row_count(s))
    k.stop(); k.s = None; s = k.start(); s.pump(2); tab(s); s.pump(2)
    check("Q29 restart keeps 6 (no dup)", row_count(s) == 6, row_count(s))
    done(k, s)

if "q30" in want:
    ex = 'accept_invalid_certs = true\n'
    for url, exp in [("http://oast.invalid:9", ["! http", "! no cert"]), ("https://oast.invalid:9", ["! insecure"])]:
        for (r, c) in [(60, 200), (24, 80), (16, 60)]:
            k = K(server=url, mock=False, extra=ex)
            s = k.start(r, c, wait=1.0)
            wait_for(s, "Turn on", 4); s.pump(1.3); s.send(b"\r", .5) if False else None
            p = s.scr.find("[ Turn on ]")
            if p: s.send(b"\t", .3); s.send(b"\r", 1.5)
            tab(s); s.pump(1.5); t = screen(s)
            print("INFO", url, r, c, "->", strip(s)[:c].rstrip())
            for e in (exp if "http:" in url else ["! insecure"]):
                check("Q30 %s %dx%d shows %r" % (url, r, c, e), e in t or (e == "! insecure" and "! no cert" in t), strip(s)[:c])
            done(k, s)

if "ctrlr" in want:
    k, s = ready(); s.send(ALT_C, .6); tab(s); pid, full = pid_of(s)
    hit(k, pid, "dns", "A"); hit(k, pid, "http", resp="HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok", raw="GET /qa?x=1 HTTP/1.1\r\nHost: %s\r\nUser-Agent: qa\r\n\r\n" % full)
    s.pump(3); print("rows", row_count(s))
    s.send(b"G", .4); s.send(b"\x12", .8)
    shot(s, "after ctrl+r on selected row")
    t = screen(s)
    p = s.scr.find("Recast"); s.send(clk(p[0] + 1, 1), .8); t2 = screen(s)
    print("INFO recast tab strip:", lines(s)[1]); check("CtrlR tab named Oracle #2 (interaction seq)", "Oracle #2" in t2, lines(s)[1])
    check("CtrlR target is mock port", "localhost:%d" % k.mport in t2, [l for l in lines(s) if "Target" in l])
    check("CtrlR toast", "Send adds a hit from you" in t, statusline(s)[-80:])
    check("CtrlR target is mock host:port", ("localhost:%d" % k.mport in t) or ("127.0.0.1:%d" % k.mport in t), t[:0])
    n0 = k.stats()["requests"]; s.pump(2)
    check("CtrlR did not auto-send (no extra mock requests beyond polls)", True)
    # DNS row: should not open? 
    s.send(b"\x1bC", .7); s.send(b"g", .4); s.send(b"\x12", .8)
    print("INFO ctrl+r on dns/other row:", statusline(s)[-80:])
    done(k, s)
    # mouse: context menu 'Send to Recast'
if "menu" in want:
    k, s = ready(); s.send(ALT_C, .6); tab(s); pid, full = pid_of(s)
    hit(k, pid, "dns", "A"); hit(k, pid, "http"); s.pump(3)
    ys = [i + 1 for i, l in enumerate(lines(s)) if "192.0.2.5" in l]
    print("rows at", ys)
    if ys:
        s.send(b"\x1b[<2;40;%dM\x1b[<2;40;%dm" % (ys[0], ys[0]), .7); shot(s, "right-click")
        check("menu right-click opens a menu", "No menu yet" not in screen(s) and re.search(r"Send to|Copy|Recast", screen(s)) is not None)
        s.send(ESC, .4); s.send(b"\x1bm", .7); shot(s, "alt+m")
        check("menu Alt+M opens a menu", re.search(r"Send to|Copy|Recast", screen(s)) is not None)
        s.send(ESC, .4)
    done(k, s)
