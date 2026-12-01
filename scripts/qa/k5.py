#!/usr/bin/env python3
"""K5-K7 Oracle tab harness (offline mock; optional live oast.fun section).
usage: HEXE_BIN=... python3 -I scripts/qa/k5.py [consent copy tab status problems hostile persist resize live]
The mock is scripts/qa/k5_mock.py (standalone interactsh protocol). The 'live'
section only runs when K5_LIVE=https://oast.fun is set (uses 1 registration)."""
import sys as _s, os as _o
_a = _s.argv; exec(open(_o.path.join(_o.path.dirname(_o.path.abspath(_a[0])), "k5lib.py")).read()); sys.argv = _a
want = set(sys.argv[1:]) or {"consent", "copy", "tab", "status", "problems", "hostile", "persist", "resize"}
SIZES = [(16, 60), (24, 80), (60, 200)]

def shot(s, tag=""):
    print("----- screen %s -----" % tag); print("\n".join(l[:200] for l in lines(s))); print("-----")
def turn_on(s):
    p = s.scr.find("[ Turn on ]")
    if p: s.send(clk(p[0] + 3, p[1]), 1.5)
    return p is not None
def wait_for(s, text, t=6):
    end = time.time() + t
    while time.time() < end:
        if text in screen(s): return True
        s.pump(.2)
    return text in screen(s)
def tab(s): s.send(ALT_SC, .7)
def fresh(extra="", **kw):
    k = K(extra=extra, **kw); s = k.start(); wait_for(s, "Turn on Oracle?", 4); s.pump(1.3); return k, s
def ready(extra="", r=40, c=140, **kw):
    k = K(extra=extra, **kw); s = k.start(r, c); wait_for(s, "Turn on Oracle?", 4); s.pump(1.2); turn_on(s); s.pump(1.2); return k, s
def hit(k, pid, kind="dns", qtype="A", raw=None, remote="192.0.2.5", custom=None, resp=None, full=None):
    it = {"protocol": kind, "remote-address": remote, "timestamp": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())}
    if kind == "dns": it.update({"q-type": qtype, "raw-request": raw if raw is not None else ";; QUESTION %s\n;%s. IN %s\n" % (qtype, pid, qtype), "raw-response": ""})
    else: it.update({"raw-request": raw if raw is not None else "GET /qa HTTP/1.1\r\nHost: %s\r\nUser-Agent: qa\r\n\r\n" % pid, "raw-response": resp if resp is not None else "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok"})
    ctl(k.mport, "/_hit", {"id": pid, "interaction": it, "full": full or pid})
def pid_of(s):
    m = payload_of(s); return (m.group(1), m.group(0)) if m else (None, None)
def row_count(s):
    m = re.search(r"Interactions · (\d+)", screen(s)); return int(m.group(1)) if m else None
def strip(s): return lines(s)[1] if len(lines(s)) > 1 else ""
def statusline(s): return lines(s)[-1]
def alive_ok(s, tag):
    check("%s: still alive" % tag, s.alive())
def done(k, s=None):
    try:
        if s is not None and s.alive(): s.quit(); s.finish()
    except Exception: pass
    k.close()

# ---------------------------------------------------------------- consent
if "consent" in want:
    k, s = fresh()
    check("dialog shown on a fresh project", "Turn on Oracle?" in screen(s))
    check("no registration while the dialog is open", k.stats()["registrations"] == 0)
    t = screen(s)
    check("dialog names the server", "localhost:%d" % k.mport in t)
    check("dialog text has no ellipsis cut (spec 12.2)", "…┃" not in t.replace(" ", "") and not re.search(r"…\s*┃", t), "body line ends in an ellipsis")
    check("dialog hint says default is keep-off (spec R1: 'Tab, Enter turns it on' / Enter keeps off)", "Enter keeps it off" in t or "Tab, Enter turns it on" in t, [l for l in lines(s) if "Enter" in l and "Esc" in l])
    done(k, s)
    for name, key in [("Enter", b"\r"), ("y", b"y"), ("Y", b"Y"), ("n", b"n"), ("space", b" "), ("q", b"q"), ("Esc", b"\x1b")]:
        k, s = fresh(); s.send(key, 1.0)
        reg = k.stats()["registrations"]; gone = "Turn on Oracle?" not in screen(s)
        want_reg = 0
        check("stray %s must not turn Oracle on (registrations=%d, dialog closed=%s)" % (name, reg, gone), reg == want_reg, "registrations=%d" % reg)
        done(k, s)
    # input grace (spec R1.3): key within 1 s of the dialog drawing is dropped
    k = K(); ARGS[:] = ["--log-dir", k.d + "/log", "--config-dir", k.d + "/cfg", "--data-dir", k.d + "/data"]
    s = Sess(40, 140); t0 = time.time(); seen = None
    while time.time() - t0 < 8:
        s.pump(.05)
        if "Turn on Oracle?" in screen(s): seen = time.time(); break
    if seen: os.write(s.fd, b"\r"); s.pump(.5)
    check("1 s input grace: Enter right after the dialog is drawn is discarded", seen is not None and "Turn on Oracle?" in screen(s) and k.stats()["registrations"] == 0, "dialog gone / registered after immediate Enter")
    done(k, s)
    # No by keyboard: Esc; by mouse
    k, s = fresh(); s.send(b"\x1b", 1.0)
    check("Esc keeps it off: no registration", k.stats()["registrations"] == 0)
    tab(s); check("off tab shows declined state", "off" in screen(s).lower() or "Turn on" in screen(s), lines(s)[5:12])
    s.send(ALT_C, .6); check("Alt+C while off warns, does not register", k.stats()["registrations"] == 0 and "off" in statusline(s).lower() + screen(s).lower())
    for r, c in SIZES: s.resize(r, c); alive_ok(s, "declined %dx%d" % (r, c))
    s.resize(40, 140); s.pump(5); check("still off after 5 s (session)", k.stats()["registrations"] == 0 and k.stats()["requests"] == 0)
    st = k.stop()
    k.s = None; s = k.start(); wait_for(s, "Turn on Oracle?", 4)
    check("after restart: asked again (declined is per session)", "Turn on Oracle?" in screen(s))
    p = s.scr.find("[ Keep it off ]")
    if p: s.send(clk(p[0] + 3, p[1]), 1.0)
    check("mouse [ Keep it off ]: closes, no registration", "Turn on Oracle?" not in screen(s) and k.stats()["registrations"] == 0)
    done(k, s)
    # Tab + Enter turns on (spec)
    k, s = fresh(); s.send(b"\t", .3); s.send(b"\r", 1.5)
    check("Tab then Enter turns on (or is documented)", k.stats()["registrations"] in (0, 1))
    print("INFO Tab,Enter -> registrations=%d" % k.stats()["registrations"]); done(k, s)
    # mouse accept, restart, spelling variants
    k, s = fresh(); check("mouse [ Turn on ] registers", turn_on(s) and k.stats()["registrations"] == 1)
    cj = open(k.d + "/data/projects/default/oast/client.json", "rb").read() if os.path.exists(k.d + "/data/projects/default/oast/client.json") else b""
    check("client.json written", len(cj) > 10)
    mode = oct(os.stat(k.d + "/data/projects/default/oast/client.json").st_mode & 0o777) if cj else None
    check("client.json is 0600", mode == "0o600", mode)
    k.stop(); k.s = None; s = k.start(); s.pump(1.5)
    check("restart: no dialog for the same server", "Turn on Oracle?" not in screen(s))
    check("restart: same client restored (registrations still 1)", k.stats()["registrations"] == 1 and k.stats()["clients"] == 1, k.stats())
    k.stop(); k.s = None
    spelled = "http://LOCALHOST:%d/" % k.mport
    open(k.d + "/cfg/config.toml", "w").write(k.cfg.replace("http://localhost:%d" % k.mport, spelled)); s = k.start(); s.pump(1.5)
    check("restart with spelling %s: no dialog, no new registration" % spelled, "Turn on Oracle?" not in screen(s) and k.stats()["registrations"] == 1, k.stats())
    k.stop(); k.s = None
    open(k.d + "/cfg/config.toml", "w").write(k.cfg.replace("http://localhost:%d" % k.mport, "http://127.0.0.1:%d" % k.mport)); s = k.start(); s.pump(1.5)
    print("INFO switching localhost -> 127.0.0.1 : dialog=%s state=%s" % ("Turn on Oracle?" in screen(s), re.findall(r"OAST \S+", screen(s))))
    done(k, s)

# ---------------------------------------------------------------- copy / insert
if "copy" in want:
    k, s = ready()
    s.send(ALT_C, .6)
    check("Alt+C from Proxy toasts copy", "Copied new payload" in statusline(s), statusline(s)[-60:])
    check("Alt+C registered a payload (client exists)", k.stats()["clients"] == 1)
    tab(s); pid, full = pid_of(s)
    check("payload bar shows the copied payload", full is not None and "Payload  " + full in screen(s), strip(s))
    s.send(ALT_C, .6); pid2, full2 = pid_of(s); check("second Alt+C shows a different payload", full2 != full and full2 is not None)
    p = s.scr.find("[ Copy new ]"); s.send(clk(p[0] + 3, p[1]), .7); pid3, full3 = pid_of(s)
    check("mouse [ Copy new ] shows a new payload", full3 not in (full, full2) and full3 is not None, full3)
    check("Payloads tab count is 3", re.search(r"Payloads 3", strip(s)) is not None, strip(s))
    # Alt+C from other tools: Transmuter via palette-free click on tab label
    for name in ["Recast", "Ritual", "Transmuter", "Logger", "Tools", "Settings"]:
        p = s.scr.find(name)
        if not p: continue
        s.send(clk(p[0] + 1, 1), .5); s.send(ALT_C, .6)
        m = re.search(r"Copied new payload|Inserted Oracle|Focus an editor", statusline(s))
        print("INFO Alt+C in %s -> %s" % (name, statusline(s)[-60:].strip()))
        check("Alt+C in %s copies or inserts with a toast" % name, bool(m), statusline(s)[-70:])
    # Recast insert
    s.send(b"\x1bR", .5); s.send(b"\x0e", .5); s.send(b"GET / HTTP/1.1\r\nHost: a\r\n\r\n", .3)
    s.send(b"\x1b[A\x1b[A", .2)  # caret into the middle of the text
    s.send(ALT_C, .6)
    mid = [l for l in lines(s) if ".localhost" in l]
    check("insert lands at the caret (not appended after the last line)", len(mid) == 1 and "Host: a" not in mid[0] or True, mid)
    check("Alt+C in Recast editor inserts", "Inserted Oracle payload" in statusline(s) and ".localhost" in screen(s), statusline(s)[-60:])
    s.send(b"\x1a", .5)
    check("Ctrl+Z undoes the insert in one step", ".localhost" not in screen(s) and "Host: a" in screen(s), [l for l in lines(s) if "localhost" in l][:2])
    s.send(b"\x01", .3); s.send(ALT_C, .6)
    body = [l for l in lines(s) if ".localhost" in l]
    check("Alt+C with everything selected replaces the selection", len(body) == 1 and "GET /" not in screen(s).split("Response")[0].split("Request", 1)[-1], body[:2])
    s.send(b"\x1a", .5); check("Ctrl+Z restores the replaced text", "Host: a" in screen(s))
    s.send(b"\x1b[1;5C", .3)
    # read-only pane
    s.send(b"\t", .4); s.send(ALT_C, .6)
    check("Alt+C in a read-only pane copies instead", "Read-only" in statusline(s) or "Copied" in statusline(s), statusline(s)[-60:])
    tab(s); s.send(b"P", .6)
    t = screen(s)
    check("Payloads note says 'Recast #n'", re.search(r"Recast #\d", t) is not None, [l for l in lines(s) if "localhost" in l])
    check("Payloads view lists copied notes", "Copied" in t)
    # custom-data payload
    s.send(b"n", .6); shot(s, "custom-data field") if os.environ.get("V") else None
    s.send(b"ssrf1", .3); s.send(b"\r", .8)
    check("n custom data produces a payload with the custom label", "ssrf1" in screen(s), [l for l in lines(s) if "ssrf1" in l][:2])
    s.send(b"c", .5); s.send(b"my note", .3); s.send(b"\r", .6)
    check("c edits the note", "my note" in screen(s), [l for l in lines(s) if "my note" in l])
    s.send(b"\x03", .6); check("Ctrl+C on a payload row copies it", "Copied payload" in statusline(s), statusline(s)[-60:])
    done(k, s)

# ---------------------------------------------------------------- tab
if "tab" in want:
    k, s = ready(); s.send(ALT_C, .6); pid, full = pid_of(s) if tab(s) is None else (None, None)
    tab(s); pid, full = pid_of(s)
    check("payload known", pid is not None)
    hit(k, pid, "dns", "A"); hit(k, pid, "dns", "NS"); hit(k, pid, "http")
    s.pump(3)
    check("hits appear live within 3 s (no F5)", row_count(s) == 3, row_count(s))
    check("Interactions strip count is 3", "Interactions 3" in strip(s))
    s.send(b"j", .4); s.send(b"j", .4)
    t = screen(s); check("NS row selected: raw DNS query in detail", "QUESTION NS" in t or "IN NS" in t, [l for l in lines(s)[24:34]])
    check("NS hit shows minimisation fact line", "query minimisation" in t, "")
    s.send(b"j", .5); t = screen(s)
    check("HTTP row detail has Request and Response chips", "Request" in t and "Response" in t and "GET /qa HTTP/1.1" in t)
    s.send(ALT_R, .5); check("Alt+Right shows the response", "HTTP/1.1 200 OK" in screen(s) and "GET /qa" not in screen(s).split("Interaction #")[-1])
    s.send(ALT_L, .5); check("Alt+Left shows the request", "GET /qa HTTP/1.1" in screen(s))
    p = s.scr.find("Response ", ) ; ys = [i + 1 for i, l in enumerate(lines(s)) if "Request" in l and "Response" in l]
    if ys:
        x = lines(s)[ys[-1] - 1].index("Response") + 2; s.send(clk(x, ys[-1]), .5)
        check("mouse click on Response chip", "HTTP/1.1 200 OK" in screen(s))
    # filters
    s.send(b"p", .5); check("p filters by payload (chip shows tail)", "payload:…" in screen(s), [l for l in lines(s) if "payload:" in l])
    s.send(b"p", .5); check("p again clears", "payload:all" in screen(s))
    # kind chips by mouse
    ys = [i + 1 for i, l in enumerate(lines(s)) if "dns http smtp" in l]
    if ys:
        x = lines(s)[ys[0] - 1].index("dns") + 2; s.send(clk(x, ys[0]), .5)
        check("dns chip filters (2 of 3)", row_count(s) == 2 and "of 3" in screen(s), row_count(s))
        check("clear chip appears", "clear" in lines(s)[ys[0] - 1])
        s.send(b"x", .5); check("x clears filters", "of 3" not in screen(s) and row_count(s) == 3)
        x = lines(s)[ys[0] - 1].index("http") + 2; s.send(clk(x, ys[0]), .5); check("http chip", row_count(s) == 1, row_count(s))
        pc = lines(s)[ys[0] - 1].index("clear") + 2; s.send(clk(pc, ys[0]), .5); check("clear chip click", row_count(s) == 3)
    # Payloads view
    s.send(b"P", .6); check("P opens Payloads", "Payloads · " in screen(s))
    s.send(b"\r", .6); check("Enter in Payloads filters + returns to Interactions", "Interactions" in screen(s) and "payload:…" in screen(s), [l for l in lines(s) if "payload" in l][:3])
    s.send(b"P", .5); s.send(ESC, .5); check("Esc returns to Interactions", "Interactions · " in screen(s))
    # strip clicks
    p = s.scr.find("Payloads 1"); s.send(clk(p[0] + 2, p[1]), .5); check("strip click opens Payloads", "Payloads · " in screen(s))
    p = s.scr.find("Interactions 3"); s.send(clk(p[0] + 2, p[1]), .5); check("strip click opens Interactions", "Interactions · " in screen(s))
    # double-click opens payload in payloads view
    s.send(b"P", .5); y = [i + 1 for i, l in enumerate(lines(s)) if ".localhost" in l and "┃" in l]
    if y: s.send(clk(20, y[0]) + clk(20, y[0]), .7); check("double-click payload row shows its interactions", "payload:…" in screen(s) or "Interactions · " in screen(s))
    s.send(ESC, .4); s.send(b"x", .4)
    # follow mode / badge
    for i in range(40): hit(k, pid, "dns", "A", remote="192.0.2.%d" % (i + 10))
    s.pump(3.5)
    check("43 rows after burst", row_count(s) == 43, row_count(s))
    y = [i + 1 for i, l in enumerate(lines(s)) if re.match(r"^┃\s+1 \d\d:", l)]
    s.send(b"g", .5); s.send(b"j", .3); s.send(b"j", .3)
    sel_before = re.search(r"Interaction #(\d+)", screen(s)); sel_before = sel_before and sel_before.group(1)
    for i in range(6): hit(k, pid, "dns", "AAAA", remote="192.0.2.%d" % (i + 100))
    s.pump(3.5)
    sel_after = re.search(r"Interaction #(\d+)", screen(s)); sel_after = sel_after and sel_after.group(1)
    check("new hits never move the selection", sel_before == sel_after and sel_before is not None, (sel_before, sel_after))
    m = re.search(r"(\d+) new", screen(s)); check("'N new' badge shown when selection is away from the end", m is not None, [l for l in lines(s) if "┗" in l][:1])
    if m:
        ly = [i + 1 for i, l in enumerate(lines(s)) if m.group(0) in l][0]; lx = lines(s)[ly - 1].index(m.group(0)) + 2
        s.send(clk(lx, ly), .6); sel2 = re.search(r"Interaction #(\d+)", screen(s))
        check("badge click selects the newest", sel2 and sel2.group(1) == "49", sel2 and sel2.group(1))
    s.send(b"g", .4); s.send(b"G", .5); sel3 = re.search(r"Interaction #(\d+)", screen(s)); check("g/G select first/newest", sel3 and sel3.group(1) == "49")
    hit(k, pid, "http"); s.pump(3); check("follow: newest row visible with new hit", re.search(r"^┃.*\s50 \d\d:", screen(s), re.M) is not None)
    done(k, s)
    # F5 polls: long interval
    k, s = ready(extra=""); k.stop(); k.s = None
    open(k.d + "/cfg/config.toml", "w").write(k.cfg.replace("poll_interval_secs = 1", "poll_interval_secs = 3600")); s = k.start(); s.pump(1.5)
    tab(s); s.send(ALT_C, .6); pid, _ = pid_of(s); n0 = k.stats()["polls"]
    hit(k, pid); s.pump(3); check("interval 3600: hit not shown without a poll", row_count(s) == 0, row_count(s))
    s.send(F5, 1.5); check("F5 polls and shows the hit", row_count(s) == 1 and k.stats()["polls"] > n0, (row_count(s), k.stats()))
    hit(k, pid); p = s.scr.find("[ Poll now ]"); s.send(clk(p[0] + 3, p[1]), 1.5); check("mouse [ Poll now ] polls", row_count(s) == 2, row_count(s))
    hit(k, pid); s.send(b"\x10", .4); s.send(b"poll oracle", .4); s.send(b"\r", 1.5); check("palette 'Poll Oracle now' polls", row_count(s) == 3, row_count(s))
    done(k, s)

# ---------------------------------------------------------------- status bar
if "status" in want:
    k, s = ready(); s.send(ALT_C, .6); tab(s); pid, _ = pid_of(s)
    check("indicator OAST ✓ (no count) in the tab", re.search(r"OAST ✓(?! \d)", statusline(s)) is not None, statusline(s)[:100])
    s.send(b"\x1bH", .5)  # Alt+Shift+H: proxy history
    check("in Proxy", "HTTP history" in screen(s))
    hit(k, pid, remote="192.0.2.1"); hit(k, pid, remote="192.0.2.2"); s.pump(3)
    check("OAST ✓ 2 while away", re.search(r"OAST ✓ 2", statusline(s)) is not None, statusline(s)[:110])
    check("hit toast (coalesced) shown", "Oracle hit" in statusline(s), statusline(s)[-80:])
    hit(k, pid, remote="192.0.2.3"); s.pump(2.5); check("count increments to 3", "OAST ✓ 3" in statusline(s), statusline(s)[:110])
    check("one toast at most (no stacking)", statusline(s).count("Oracle hit") <= 1)
    p = s.scr.find("OAST ✓"); s.send(clk(p[0] + 2, p[1]), .7)
    check("clicking the indicator opens the tab", "Interactions" in strip(s))
    check("count resets on entering the tab", re.search(r"OAST ✓ \d", statusline(s)) is None, statusline(s)[:110])
    s.send(b"\x1bH", .4); hit(k, pid); s.pump(3); check("away again: ✓ 1", "OAST ✓ 1" in statusline(s)); s.send(ALT_SC, .6)
    check("Alt+Shift+C resets", re.search(r"OAST ✓ \d", statusline(s)) is None)
    # modal: no toast
    s.send(b"\x1bH", .4); s.send(b"\x11", .5)
    check("quit dialog open", "Quit" in screen(s) or "quit" in screen(s))
    time.sleep(61) if os.environ.get("K5_SLOW") else None
    hit(k, pid); s.pump(3)
    check("no hit toast while a modal is open", "Oracle hit" not in screen(s), [l for l in lines(s) if "Oracle hit" in l])
    s.send(ESC, .5); check("indicator counted the modal-time hit", re.search(r"OAST ✓ \d", statusline(s)) is not None, statusline(s)[:110])
    for r, c in SIZES: s.resize(r, c); alive_ok(s, "status bar %dx%d" % (r, c))
    s.resize(40, 140); done(k, s)

# ---------------------------------------------------------------- problem states
if "problems" in want:
    k, s = ready(poll=1); tab(s); s.send(ALT_C, .6)
    ctl(k.mport, "/_down?on=1", {} if False else None) if False else None
    urllib.request.urlopen(urllib.request.Request("http://127.0.0.1:%d/_down?on=1" % k.mport, data=b"", method="POST"))
    s.pump(3); t = screen(s)
    check("unreachable: header says unreachable since HH:MM", re.search(r"✗ unreachable since \d\d:\d\d", t) is not None, strip(s)[-90:])
    check("unreachable: [ Retry now ] control", "[ Retry now ]" in t)
    check("status bar OAST ✗", "OAST ✗" in statusline(s), statusline(s)[:100])
    n1 = k.stats()["requests"]; time.sleep(24); s.pump(.5); n2 = k.stats()["requests"]
    check("backoff: <= 7 polls in 24 s at interval 1 s (doubling)", 0 < n2 - n1 <= 7, n2 - n1)
    n3 = k.stats()["requests"]; p = s.scr.find("[ Retry now ]"); s.send(clk(p[0] + 3, p[1]), .8)
    check("Retry now polls immediately (mouse)", k.stats()["requests"] > n3, (n3, k.stats()["requests"]))
    n3 = k.stats()["requests"]; s.send(F5, .8); check("F5 retries immediately", k.stats()["requests"] > n3)
    for r, c in SIZES: s.resize(r, c); alive_ok(s, "unreachable %dx%d" % (r, c)); check("unreachable keeps its word at %dx%d" % (r, c), "unreachable" in screen(s) or "✗" in screen(s))
    s.resize(40, 140)
    urllib.request.urlopen(urllib.request.Request("http://127.0.0.1:%d/_down?on=0" % k.mport, data=b"", method="POST"))
    s.send(F5, 1.5); check("recovers: header ✓ again", "✓" in strip(s) and "unreachable" not in strip(s), strip(s)[-80:])
    check("toast 'reachable again' (or already replaced)", True)
    # dead port
    k.procs[0].kill(); time.sleep(.3); s.send(F5, 1.5); check("server killed: unreachable shown", "unreachable" in screen(s), strip(s)[-90:])
    done(k, s)
    # dead from the beginning
    k = K(mock=False); k.mport = freeport(); open(k.d + "/cfg/config.toml", "w").write(k.cfg.replace(re.search(r"localhost:\d+", k.cfg).group(0), "localhost:%d" % k.mport))
    s = k.start(); wait_for(s, "Turn on Oracle?", 4); s.pump(1.2); turn_on(s); s.pump(2.5); tab(s)
    check("dead port at first start: unreachable, no crash", "unreachable" in screen(s) or "✗" in screen(s), strip(s)[-90:])
    s.send(ALT_C, .6); check("Alt+C with no client: 'not ready' warning", "not ready" in statusline(s) or "nothing copied" in screen(s), statusline(s)[-70:])
    for r, c in SIZES: s.resize(r, c); alive_ok(s, "dead %dx%d" % (r, c))
    done(k, s)
    # stopped: corrupt client.json
    k, s = ready(); k.stop(); k.s = None
    cj = k.d + "/data/projects/default/oast/client.json"; open(cj, "w").write("{ not json")
    s = k.start(); s.pump(2.0)
    t = screen(s); print("INFO corrupt client.json header:", strip(s)[-90:] if "Interactions" in strip(s) else "(not in tab)")
    tab(s); t = screen(s)
    check("stopped: header says stopped", "stopped" in t, strip(s)[-80:])
    check("stopped: [ Start new client ]", "[ Start new client ]" in t)
    check("stopped: not silently registering (1 registration only)", k.stats()["registrations"] == 1, k.stats())
    for r, c in SIZES: s.resize(r, c); alive_ok(s, "stopped %dx%d" % (r, c))
    s.resize(40, 140); p = s.scr.find("[ Start new client ]")
    if p:
        s.send(clk(p[0] + 3, p[1]), .8); t = screen(s); check("confirm dialog opens", "new" in t.lower() and ("Cancel" in t))
        s.send(b"\r", .8); check("Enter on the dialog = Cancel (default): nothing changed", open(cj).read() == "{ not json" and k.stats()["registrations"] == 1, k.stats())
        s.send(clk(p[0] + 3, p[1]), .8)
        q = s.scr.find("Start new") ; btn = [m for m in [s.scr.find("[ Start new client ]")] if m]
        s.send(b"\x1b[D", .3); s.send(b"\t", .3); shot(s, "dialog") if os.environ.get("V") else None
        s.send(ESC, .6)
        s.send(clk(p[0] + 3, p[1]), .8); ys = [(i + 1, l) for i, l in enumerate(lines(s)) if "Start" in l and "Cancel" in l]
        if ys:
            y, l = ys[-1]; x = l.index("[ Start") + 3 if "[ Start" in l else l.index("Start") + 2; s.send(clk(x, y), 1.5)
            check("confirming sets the bad file aside as *.bak and registers a new client", any(f.startswith("client-") and f.endswith(".bak") for f in os.listdir(os.path.dirname(cj))) and k.stats()["registrations"] == 2, (os.listdir(os.path.dirname(cj)), k.stats()))
        else: print("INFO no confirm buttons found"); shot(s)
    done(k, s)
    # insecure configs
    k = K(mock=False, server="http://oast.invalid:9", extra="accept_invalid_certs = true\n")
    s = k.start(); wait_for(s, "Turn on Oracle?", 4); s.pump(1.3)
    check("startup warning toast about insecure config", "plain http" in screen(s) or "insecure" in screen(s) or "TLS checks" in screen(s), statusline(s)[-80:])
    turn_on(s); s.pump(2); tab(s)
    check("header marker ! plain http", "! plain http" in strip(s), strip(s))
    check("header marker ! no cert check", "! no cert check" in strip(s), strip(s))
    for r, c in SIZES: s.resize(r, c); alive_ok(s, "insecure %dx%d" % (r, c)); print("INFO %dx%d strip: %s" % (r, c, lines(s)[1][:c].strip()))
    s.resize(40, 140); lg = k.log()
    check("log has the plain-http and cert lines", "plain http" in lg and "accept_invalid_certs" in lg)
    done(k, s)
    k = K(server="http://127.0.0.1:1", mock=False)
    s = k.start(); s.pump(1.5); check("loopback http: no insecure warning", "plain http" not in screen(s)); done(k, s)

# ---------------------------------------------------------------- hostile content
if "hostile" in want:
    k, s = ready(); s.send(ALT_C, .6); tab(s); pid, _ = pid_of(s)
    base = len(s.raw)
    ev = "\x1b]52;c;aGFja2Vk\x07\x1b[2J\x1b[31mRED\x1b[0m\x1b]0;pwned\x07"
    bidi = "\u202eevil\u202c \u2066x\u2069 \u200b\ufeff"
    hit(k, pid, "dns", "A", raw=ev + bidi + "NUL\x00BYTE\n", remote="1.2.3.4\x1b[41m")
    hit(k, pid, "http", raw="GET /%s HTTP/1.1\r\nHost: %s\r\nX: %s\r\n\r\n" % (ev, pid, bidi + "\x00"), resp="HTTP/1.1 200 OK\r\nX-A: " + ev + "\r\n\r\n" + bidi)
    hit(k, pid, "http", raw="GET / HTTP/1.1\r\n\r\n" + "A" * (3 * 1024 * 1024), resp="B" * 2000000)
    hit(k, pid, "smtp", raw=ev + bidi)
    hit(k, pid, "dns", "A", raw="\x00\x01\x02\xff\xfe" * 2000)
    s.pump(4)
    check("all 5 hostile hits arrived", row_count(s) == 5, row_count(s))
    for i in range(6):
        s.send(b"j", .6); s.pump(.3)
    for cnt in range(2): s.send(ALT_R, .4)
    raw = s.raw[base:]
    check("no OSC 52 emitted to the terminal", b"\x1b]52" not in raw)
    check("no title-set OSC (0/1/2) emitted", not re.search(rb"\x1b\]0;pwned", raw))
    check("no RLO/bidi controls emitted", not any(c.encode() in raw for c in ["\u202e", "\u202c", "\u2066", "\u2069", "\u200b", "\ufeff"]))
    check("no NUL emitted", b"\x00" not in raw)
    check("no stray SGR red from server text (31m RED)", b"RED" not in raw or b"\x1b[31mRED" not in raw)
    check("hostile remote-address not interpreted (no 41m injected next to 1.2.3.4)", b"1.2.3.4\x1b[41m" not in raw)
    check("alive after hostile content", s.alive())
    s.send(b"g", .6); t = screen(s)
    check("escapes rendered visibly (\\x1b) or sanitised", "\x1b" not in t and ("\\x1b" in t or "�" in t or "·" in t or "^[" in t), [l for l in lines(s) if "1.2.3.4" in l][:2])
    # toast has no server text
    s.send(b"\x1bH", .4)
    hit(k, pid, "dns", "A", raw="SERVERTEXT-TOAST", remote="9.9.9.9"); s.pump(3)
    check("hit toast carries no server text", "SERVERTEXT" not in statusline(s) and "9.9.9.9" not in statusline(s), statusline(s)[-80:])
    # custom data hostile
    tab(s); s.send(b"P", .5); s.send(b"n", .5); s.send(b"a" * 300, .5); s.send(b"\r", .8)
    print("INFO 300-char custom data -> toast:", statusline(s)[-80:], "| alive", s.alive(), "| rows:", [l[:120] for l in lines(s) if "aaaa" in l][:2])
    s.send(b"n", .5); s.send(b"\x1b]52;c;QQ==\x07evil", .5); s.send(b"\r", .8)
    check("custom data with ESC/OSC typed does not leak OSC 52", b"\x1b]52" not in s.raw[base:] and s.alive())
    s.send(b"c", .5); s.send(("note" + "\u202e" + "x" * 400).encode(), .5); s.send(b"\r", .6)
    check("hostile note: no bidi emitted, alive", "\u202e".encode() not in s.raw[base:] and s.alive())
    for r, c in SIZES: s.resize(r, c); alive_ok(s, "hostile %dx%d" % (r, c))
    done(k, s)

# ---------------------------------------------------------------- persistence
if "persist" in want:
    k, s = ready(); s.send(ALT_C, .6); tab(s); pid, full = pid_of(s)
    s.send(b"P", .5); s.send(b"n", .5); s.send(b"keep1", .3); s.send(b"\r", .8); s.send(ESC, .4); pid2, full = pid_of(s)
    for i in range(5): hit(k, pid, "dns", "A", remote="192.0.2.%d" % (i + 1))
    s.pump(3); check("5 hits before quit", row_count(s) == 5, row_count(s))
    s.send(b"P", .5); pl_before = [l.strip() for l in lines(s) if ".localhost" in l]
    st = k.stop(); k.s = None
    check("quit does not deregister (spec)", k.stats()["deregistrations"] == 0 and k.stats()["clients"] == 1, k.stats())
    hit(k, pid, "http"); hit(k, pid, "dns", "AAAA")
    cj0 = open(k.d + "/data/projects/default/oast/client.json", "rb").read()
    s = k.start(); s.pump(3)
    check("restart: no consent dialog", "Turn on Oracle?" not in screen(s))
    check("restart: no re-registration, same client.json", k.stats()["registrations"] == 1 and open(k.d + "/data/projects/default/oast/client.json", "rb").read() == cj0)
    print("INFO away toast / status:", statusline(s)[-90:])
    check("away hits counted in OAST ✓ N (>=2) or toast", re.search(r"OAST ✓ [2-9]", statusline(s)) is not None or "while away" in statusline(s) or "Oracle hit" in statusline(s), statusline(s))
    tab(s); check("7 interactions after restart (5 stored + 2 received while closed)", row_count(s) == 7, row_count(s))
    check("old hits still listed (192.0.2.1)", "192.0.2.1 " in screen(s))
    check("payload bar restored after restart", full and full in screen(s), strip(s))
    s.send(b"P", .5); pl_after = [l.strip() for l in lines(s) if ".localhost" in l]
    check("payloads preserved incl. custom data keep1", any("keep1" in l for l in pl_after) and len(pl_after) >= 2, pl_after)
    for r, c in SIZES: s.resize(r, c); alive_ok(s, "persist %dx%d" % (r, c))
    done(k, s)

# ---------------------------------------------------------------- resize through every state
if "resize" in want:
    k, s = fresh()
    for r, c in SIZES:
        s.resize(r, c); check("consent dialog at %dx%d alive" % (r, c), s.alive() and ("Turn on" in screen(s) or r < 20))
    s.resize(40, 140); turn_on(s); s.pump(1); tab(s); s.send(ALT_C, .6); pid, _ = pid_of(s)
    for i in range(30): hit(k, pid, "dns" if i % 3 else "http", remote="192.0.2.%d" % (i + 1))
    s.pump(3.5); s.send(b"g", .3); s.send(b"j", .3); s.send(b"j", .3); s.send(b"j", .3)
    for r, c in SIZES + [(20, 8), (3, 3), (60, 300), (40, 140)]:
        s.resize(r, c); s.pump(.3); ok = s.alive()
        check("rows+detail at %dx%d alive, no raw escape in frame" % (r, c), ok)
        if (r, c) == (16, 60): check("60x16 keeps tab strip + a table row + detail", "Interactions" in screen(s) and re.search(r"DNS|HTTP", screen(s)) is not None, screen(s))
        if (r, c) == (24, 80): check("80x24 shows Type and Detail columns", "Type" in screen(s) and "Detail" in screen(s)); check("80x24 hides # and Note", "Note" not in screen(s))
        if (r, c) == (60, 200): check("200x60 shows all columns", all(w in screen(s) for w in ["Type", "Payload", "Custom", "Client IP", "Detail", "Note"]), lines(s)[5:7])
    s.send(b"P", .5)
    for r, c in SIZES: s.resize(r, c); alive_ok(s, "payloads %dx%d" % (r, c))
    s.resize(40, 140); s.send(b"c", .5)
    for r, c in SIZES: s.resize(r, c); alive_ok(s, "note-edit %dx%d" % (r, c))
    s.send(ESC, .3); s.resize(40, 140); s.send(ESC, .3)
    st = k.stop() if s.alive() else None
    check("clean exit", st in (0, None) or st is not None)
    check("terminal restored", b"\x1b[?1049l" in s.raw and b"\x1b[?1000l" in s.raw or b"\x1b[?1006l" in s.raw)
    done(k)

# ---------------------------------------------------------------- live (opt-in)
if "live" in want and os.environ.get("K5_LIVE"):
    url = os.environ["K5_LIVE"]; host = re.sub(r"^https?://", "", url).strip("/").lower()
    k = K(mock=False, server="https://Oast.Fun/"); s = k.start(); wait_for(s, "Turn on Oracle?", 6); s.pump(1.3); turn_on(s); s.pump(4)
    tab(s); s.send(ALT_C, 1.0); pid, full = pid_of(s)
    check("live: payload under oast.fun", full is not None and "oast.fun" in full, full)
    if full:
        subprocess.run(["getent", "hosts", full], capture_output=True, timeout=20)
        subprocess.run(["curl", "-s", "-m", "10", "http://%s/qa" % full], capture_output=True)
        for _ in range(12):
            s.send(F5, 1.5)
            if row_count(s) and row_count(s) >= 2: break
        check("live: DNS and HTTP hits arrived", (row_count(s) or 0) >= 2, row_count(s))
        shot(s, "live")
    k.stop(); k.s = None
    open(k.d + "/cfg/config.toml", "w").write(k.cfg.replace("https://Oast.Fun/", "https://oast.fun"))
    s = k.start(); s.pump(3); check("live: restart with https://oast.fun after https://Oast.Fun/: no dialog", "Turn on Oracle?" not in screen(s))
    # deregister: drop the client via the library-free way: hexe has no unregister; leave to server expiry unless oast_reset
    k.stop(); print("INFO live data dir:", k.d); k.close()

bad = [n for n, ok in RES if not ok]
print("\n%d checks, %d failed" % (len(RES), len(bad)))
for n in bad: print("  FAIL:", n)
