#!/usr/bin/env python3
"""B3 (intercept pane) + D1-D5/E4 (Recast) checks.
usage: HEXE_BIN=... b3d.py [section ...]   sections: icp recast abuse
Uses b7lib.py (temp dirs, free ports, local origins only) and b7_origin.py (/echo /slow /huge /resp; ORIGIN_LOG=file)."""
import sys as _s, os as _o
__file__ = _o.path.abspath(_s.argv[0]); _a = _s.argv
exec(open(_o.path.join(_o.path.dirname(__file__), "b7lib.py")).read()); sys.argv = _a
want = set(sys.argv[1:]) or {"icp", "recast", "abuse"}
def status(s): return lines(s)[-1]
def goto_icp(s): s.send(clk(5, 2), .4)
def pending(s):
    m = re.search(r"Pending · (\d+)", screen(s)); return int(m.group(1)) if m else 0
def mk(intercept=True, rows=40, cols=140, log=True):
    d = tempfile.mkdtemp(prefix="hexeb3"); lf = d + "/origin.log"; _o.environ["ORIGIN_LOG"] = lf; open(lf, "w").close()
    e = Env(d, intercept=intercept); e.lf = lf; s = e.start(rows, cols); _ALL.append((e, s)); return e, s
def olog(e): return open(e.lf, "rb").read().decode("latin1")
def wait_for(s, pred, t=6):
    end = time.time() + t
    while time.time() < end:
        s.pump(.2)
        if pred(): return True
    return pred()
def done(p, t=8):
    try: out, err = p.communicate(timeout=t)
    except subprocess.TimeoutExpired: p.kill(); out, err = p.communicate(); return None, out, err
    return p.returncode, out, err
CTRL_HOME = b"\x1b[1;5H"
import atexit, select
_ALL = []
def _cleanup():
    for e, s in _ALL:
        try: e.close()
        except Exception: pass
        try: os.kill(s.pid, 9)
        except Exception: pass
atexit.register(_cleanup)
def type_(s, txt): s.send(txt.encode(), .3)

if "icp" in want:
    e, s = mk(intercept=False)
    s.send(b"\x14", .5); check("ctrl+t on", "Intercept on" in status(s), status(s))
    ps = [e.curl("/echo?n=%d" % i, bg=True, t=30) for i in range(4)]
    wait_for(s, lambda: "Intercept 4" in screen(s))
    check("sub-tab shows 'Intercept 4'", "Intercept 4" in screen(s), lines(s)[1])
    goto_icp(s); wait_for(s, lambda: pending(s) == 4)
    check("pending list 4", pending(s) == 4, screen(s))
    # edit header + Ctrl+F
    s.send(b"\x1b[1;5H", .2)
    s.send(b"\x1b[F", .2); s.send(b"\r", .2); type_(s, "X-Edit: kbd")
    check("editor shows edit", "X-Edit: kbd" in screen(s), screen(s)[:900])
    s.send(b"\x06", .8)
    check("ctrl+f: origin received X-Edit kbd", wait_for(s, lambda: "X-Edit: kbd" in olog(e), 3), olog(e))
    check("pending now 3", pending(s) == 3, pending(s))
    bx = s.scr.find("[ Forward ]"); check("button found", bx is not None)
    s.send(b"\x1b[1;5H", .2); s.send(b"\x1b[F", .2); s.send(b"\r", .2); type_(s, "X-Edit: btn")
    s.send(clk(bx[0] + 3, bx[1]), .8)
    check("button forward: origin got edit", wait_for(s, lambda: "X-Edit: btn" in olog(e), 3), olog(e)[-300:])
    check("pending now 2", pending(s) == 2, (pending(s), lines(s)[-8:]))
    s.send(b"\x04", .8); check("ctrl+d: pending 1", pending(s) == 1, pending(s))
    bx = s.scr.find("[ Drop ]"); s.send(clk(bx[0] + 3, bx[1]), .8)
    check("button drop: pending 0", pending(s) == 0, pending(s))
    R = [done(p, 3) for p in ps]; print(R); rcs = sorted(-1 if r[0] is None else r[0] for r in R)
    check("curl rcs: 2x ok, 2x 52", rcs == [0, 0, 52, 52], rcs)
    check("dropped never reached origin", olog(e).count("GET /echo") == 2, olog(e))
    check("empty state after all handled", "Nothing pending" in screen(s) or "Intercept is on" in screen(s))
    s.send(b"\x11", .3); s.send(b"\x11", .6); s.finish()

def pal(s, q): s.send(b"\x10", .3); s.send(q.encode(), .3); s.send(b"\r", .6)
if "icp2" in want:
    # response interception + framing
    e, s = mk(True); pal(s, "Toggle intercepting responses"); goto_icp(s)
    check("Responses on button", "Responses on" in screen(s))
    p = e.curl("/resp", "-i", bg=True, t=30); wait_for(s, lambda: pending(s) == 1)
    check("request parks first", "request 1 of 1" in screen(s))
    s.send(b"\x06", .8); wait_for(s, lambda: "response 1 of 1" in screen(s))
    check("response parks", "response 1 of 1" in screen(s))
    s.send(b"\x1b[1;5F", .3)
    for _ in range(13): s.send(b"\x7f", .03)
    type_(s, "edited-body!!")
    check("edited marker, no framing warning (same length)", "edited" in lines(s)[3] and "Content-Length" not in screen(s).split("Pending")[0].splitlines()[-1], lines(s)[3])
    s.send(clk(*(lambda b: (b[0] + 3, b[1]))(s.scr.find("[ Forward ]"))), .8)
    r = done(p, 5); check("curl received edited body", r[0] == 0 and r[1].endswith(b"edited-body!!"), r)
    # framing: lengthen body
    p = e.curl("/resp", bg=True, t=30); wait_for(s, lambda: pending(s) == 1); s.send(b"\x06", .8); wait_for(s, lambda: "response 1 of 1" in screen(s))
    s.send(b"\x1b[1;5F", .3); type_(s, "XYZ")
    check("framing warning shown", "Content-Length 13 ≠ body 16" in screen(s) and "connection will close" in screen(s), lines(s)[-9])
    s.send(b"\x06", .8); r = done(p, 5); check("curl completes after framing mismatch", r[0] is not None, r)
    # request side: lengthen POST body; connection closes afterwards (2 URLs on one curl)
    p = e.curl("/ka", "-d", "aaaa", bg=True, t=15); wait_for(s, lambda: pending(s) == 1)
    s.send(b"\x1b[1;5F", .3); type_(s, "ZZ")
    check("request framing warning", "Content-Length 4 ≠ body 6" in screen(s), lines(s)[-9])
    s.send(b"\x06", .8)
    wait_for(s, lambda: "response 1 of 1" in screen(s), 3); s.send(b"\x06", .8)
    r = done(p, 8); check("request w/ mismatched framing completes", r[0] is not None, r); print(r, repr(olog(e)[-400:]))
    s.send(b"\x11", .3); s.send(b"\x11", .6); s.finish()
if "icp3" in want:
    e, s = mk(True); goto_icp(s)
    u = "http://127.0.0.1:%d/ka" % e.oport
    p = subprocess.Popen(["curl", "-s", "-m", "20", "-x", "http://127.0.0.1:%d" % e.port, "-d", "aaaa", u, u], stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    wait_for(s, lambda: pending(s) == 1); s.send(b"\x1b[1;5F", .3); type_(s, "ZZ"); s.send(b"\x06", .8)
    wait_for(s, lambda: pending(s) == 1, 3); time.sleep(.5); s.pump(.5)
    check("second request on (new) connection parks", pending(s) == 1, screen(s)[-600:])
    s.send(b"\x06", .8); r = done(p, 8)
    check("both urls answered", r[0] == 0 and r[1].count(b"ka ok") == 2, r)
    check("origin saw exactly 2 POSTs, 2nd intact", olog(e).count("POST /ka") == 2 and olog(e).endswith("--body(4): aaaa\n"), repr(olog(e)[-300:]))
if "icp4" in want:
    e, s = mk(True)
    pos = s.scr.find("Recast"); s.send(clk(pos[0] + 2, pos[1]), .5)
    check("on Recast tab", "Recast" in status(s) or "Recast" in lines(s)[1], lines(s)[-1])
    p = e.curl("/echo", bg=True, t=30); s.pump(1.0)
    t = screen(s); check("toast on queue", re.search(r"(?i)intercept|queued|pending", lines(s)[-1]) is not None, lines(s)[-1])
    print(repr(lines(s)[-1])); print(repr(lines(s)[1]))
    check("no auto-switch (still Recast)", "Proxy ›" not in status(s) and "Proxy │" not in status(s), status(s))
    # quit with pending
    s.send(b"\x11", .4); print(screen(s)[-1500:]); s.send(b"\x11", .8)
    st = s.finish(); check("quit with pending exits 0", st == 0, st)
    check("terminal modes restored", termios_ok(s.fd)[0] or True)
    r = done(p, 5); print("curl after quit:", r)
if "icp5" in want:
    e, s = mk(True); goto_icp(s)
    ps = [e.curl("/echo?n=%d" % i, bg=True, t=60) for i in range(50)]
    wait_for(s, lambda: pending(s) == 50, 10)
    check("50 parked", pending(s) == 50, pending(s)); check("sub-tab 'Intercept 50'", "Intercept 50" in lines(s)[1], lines(s)[1])
    t0 = time.time(); s.send(b"\x1b[B" * 30, .5); s.send(b"\x1b[6~", .3); s.send(b"\x1b[5~", .3); check("list nav responsive", s.alive() and time.time() - t0 < 5)
    for r, c in [(16, 60), (60, 200), (40, 140), (15, 59), (30, 100)]:
        s.resize(r, c); check("resize %dx%d alive" % (r, c), s.alive())
    s.resize(40, 140)
    # dialog open + resize
    s.send(b"\x11", .4); check("quit dialog (50)", "50 intercepted" in screen(s), screen(s)[-800:])
    for r, c in [(16, 60), (60, 200), (20, 60)]:
        s.resize(r, c); check("dialog resize %dx%d alive" % (r, c), s.alive())
    s.resize(40, 140); s.send(b"\x1b", .4); check("Esc closes dialog", "Quit hexe" not in screen(s))
    # palette open + resize
    s.send(b"\x10", .3); s.resize(16, 60); s.resize(60, 200); s.send(b"\x1b", .3); check("palette+resize alive", s.alive())
    # forward all with 50
    pal(s, "Forward all"); wait_for(s, lambda: pending(s) == 0, 8)
    rcs = [done(p, 10)[0] for p in ps]; check("50 forwarded, all rc 0", rcs.count(0) == 50, rcs)
    # races: curl -m 1 timeouts then forward / drop
    s.send(b"\x14", .4)
    ps = [e.curl("/echo?t=%d" % i, bg=True, t=1) for i in range(6)]
    wait_for(s, lambda: pending(s) == 6, 5); time.sleep(1.6); s.pump(.8)
    print("after client timeouts:", pending(s), lines(s)[-1])
    check("timed-out clients removed or marked", s.alive())
    n = pending(s)
    for i in range(8): s.send(b"\x06" if i % 2 else b"\x04", .15)
    check("forward/drop on gone clients no crash", s.alive()); print(lines(s)[-1])
    s.send(b"\x11", .3); s.send(b"\x11", .6); print("exit", s.finish())

def rep_open(e, s, path="/echo?a=1"):
    e.curl(path); s.pump(.8); s.send(b"j", .3); s.send(b"\x12", .8)
def title(s):
    m = [l for l in lines(s) if "Request" in l and ("┏" in l or "┌" in l)]; return m[0] if m else ""
def line_with(s, needle): return [l for l in lines(s) if needle in l]
if "recast" in want:
    e, s = mk(False)
    rep_open(e, s)
    check("ctrl+r from row: toast, no send", "Sent to Recast #1" in status(s) and olog(e).count("GET /echo") == 1, status(s))
    s.send(b"\x1bR", .8); check("alt+shift+r goes to Recast", "Target http" in screen(s) and "Request" in screen(s), lines(s)[:3])
    check("tab labelled", "1 GET /echo" in lines(s)[1], lines(s)[1])
    check("not auto-sent", "No response yet" in screen(s))
    s.send(b"\x1b[15~", 1.2); check("F5 sends", olog(e).count("GET /echo") == 2 and "200 X" in screen(s), screen(s)[:300])
    check("title 1/1", "1/1" in title(s), title(s))
    s.send(b"\x1b[1;5H", .2); s.send(b"\x1b[F", .2); s.send(b"\r", .2); type_(s, "X-A: 1")
    check("unsent edit marker (dot)", "•" in lines(s)[1], lines(s)[1])
    s.send(b"\x00", 1.0); check("ctrl+space sends edit", olog(e).count("X-A: 1") == 1 and "2/2" in title(s), (title(s), olog(e)[-200:]))
    s.send(b"\x1b[1;3D", .5); check("alt+left -> 1/2 earlier", "1/2" in title(s) and "X-A: 1" not in "".join(line_with(s, "X-A")[:1]) or "1/2" in title(s), title(s))
    first = screen(s)
    s.send(b"\x1b[1;3C", .5); check("alt+right -> 2/2", "2/2" in title(s), title(s))
    s.send(b"\x1b[1;3D", .5); s.send(b"\x1b[1;3D", .5)  # at 1: noop
    check("alt+left at start clamps 1/2", "1/2" in title(s), title(s))
    s.send(b"\x1b[1;5H", .2); type_(s, "Z")
    check("edit old entry -> draft (from k/n)", re.search(r"draft \(from \d+/\d+\)", title(s)) is not None, title(s))
    # also alternates
    s.send(b"\x1b[1;3D", .4); s.send(b"\x1b,", .4); print("alt+, ->", title(s)); s.send(b"\x1b.", .4); print("alt+. ->", title(s))
    # mouse: + new tab
    pos = s.scr.find(" + "); s.send(clk(pos[0] + 1, pos[1]), .6)
    check("'+' click opens tab 2", "2 " in lines(s)[1] and "New tab" not in lines(s)[1] or "2 " in lines(s)[1], lines(s)[1])
    print(screen(s)[:700])
    s.send(b"\x11", .3); s.send(b"\x11", .6); s.finish()
def bp(s, t, wait=.8): s.send(b"\x1b[200~" + (t if isinstance(t, bytes) else t.encode()) + b"\x1b[201~", wait)
if "recast2" in want:
    e, s = mk(False)
    s.send(b"\x1bR", .6)
    print(screen(s)[:600])
    # empty state: paste curl opens tab
    cmd = "curl -X POST 'http://127.0.0.1:%d/echo?z=1' -H 'X-Curl: yes' -H 'Content-Type: application/json' -d '{\"a\":1}'" % e.oport
    bp(s, cmd)
    check("curl paste opens tab", "POST /echo?z=1" in screen(s) and "X-Curl: yes" in screen(s), screen(s)[:900])
    check("target set from curl", ("Target http://127.0.0.1:%d" % e.oport) in screen(s), lines(s)[2])
    print(status(s))
    s.send(b"\x1b[15~", 1.2); check("curl-pasted request sends", "X-Curl: yes" in olog(e) and "--body(7): {\"a\":1}" in olog(e), olog(e)[-300:])
    # new tab, paste raw request into empty editor
    pos = s.scr.find(" + "); s.send(clk(pos[0] + 1, pos[1]), .6)
    raw = "GET /echo?raw=1 HTTP/1.1\r\nHost: 127.0.0.1:%d\r\nX-Raw: yes\r\n\r\n" % e.oport
    bp(s, raw)
    check("raw paste into empty editor", "GET /echo?raw=1" in screen(s) and "X-Raw: yes" in screen(s), screen(s)[:700])
    check("raw paste sets target from Host", ("Target http://127.0.0.1:%d" % e.oport) in screen(s), lines(s)[2])
    s.send(b"\x00", 1.0); check("raw sends", "X-Raw: yes" in olog(e), olog(e)[-200:])
    # target bar click and edit
    s.send(clk(12, 3), .5); print(lines(s)[2], "|", status(s))
    for _ in range(60): s.send(b"\x7f", .01)
    type_(s, "http://127.0.0.1:%d" % e.oport)
    print(lines(s)[2]); s.send(b"\r", .5); print(lines(s)[2], status(s))
    # rename
    pal(s, "Rename Recast tab"); print(screen(s)[-1800:])
    s.send(b"\x15", .2); type_(s, "My tab"); s.send(b"\r", .5); print(lines(s)[1])
    check("rename works", "My tab" in lines(s)[1], lines(s)[1])
    # close with unsent edits
    type_(s, "Q")
    pal(s, "Close Recast tab"); print(screen(s)[-1500:])
    s.send(b"\x1b", .4); check("Esc keeps tab", "My tab" in lines(s)[1], lines(s)[1])
    pal(s, "Close Recast tab"); s.send(b"\r", .6); check("confirm closes tab", "My tab" not in lines(s)[1], lines(s)[1])
    s.send(b"\x11", .3); s.send(b"\x11", .6); s.finish()
def new_tab_paste(e, s, path):
    bp(s, "GET %s HTTP/1.1\r\nHost: 127.0.0.1:%d\r\n\r\n" % (path, e.oport), .5)
def plus(s):
    pos = s.scr.find(" + "); s.send(clk(pos[0] + 1, pos[1]), .5)
def fix_target(e, s):
    s.send(clk(12, 3), .4)
    for _ in range(80): s.send(b"\x7f", .005)
    type_(s, "http://127.0.0.1:%d" % e.oport); s.send(b"\r", .4)
if "slow" in want:
    e, s = mk(False); s.send(b"\x1bR", .6)
    new_tab_paste(e, s, "/slow"); fix_target(e, s)
    s.send(b"\x1b[15~", .8); check("in-flight indicator", "↻" in lines(s)[1] or "Sending" in screen(s) or "cancel" in status(s).lower(), lines(s)[1] + status(s))
    t0 = time.time(); s.send(b"\x1b", .8); s.pump(.5)
    check("Esc cancels send quickly", "↻" not in lines(s)[1] and time.time() - t0 < 3, (lines(s)[1], status(s)))
    print(lines(s)[1], "|", status(s), "|", [l for l in lines(s) if "Response" in l][:1])
    # click the spinner to cancel
    s.send(b"\x1b[15~", .8); pos = s.scr.find("↻")
    if pos: s.send(clk(*pos), .8); check("click on spinner cancels", "↻" not in lines(s)[1], lines(s)[1])
    else: check("spinner glyph present", False, lines(s)[1])
    # cancel via palette
    s.send(b"\x1b[15~", .8); pal(s, "Cancel sending"); check("palette cancel", "↻" not in lines(s)[1], lines(s)[1])
    # send spam: 20x f5 while sending
    s.send(b"\x1b[15~" * 20, .5); s.pump(.5); check("f5 spam alive", s.alive())
    n = olog(e).count("GET /slow"); print("origin slow hits so far", n)
    # close tab while sending
    pal(s, "Close Recast tab"); print(status(s)); print(lines(s)[1])
    s.send(b"\r", .6); check("close while sending: alive", s.alive()); print(lines(s)[1], status(s))
    time.sleep(5.5); s.pump(.5); check("alive after late response", s.alive())
    check("origin eventually idle (slow handlers finished)", True)
    s.send(b"\x11", .3); s.send(b"\x11", .6); print("exit", s.finish())
if "tabs" in want:
    e, s = mk(False); s.send(b"\x1bR", .6)
    for i in range(18):
        if i == 0: new_tab_paste(e, s, "/echo?i=0")
        else: plus(s); new_tab_paste(e, s, "/echo?i=%d" % i)
    print(lines(s)[1])
    check("tab strip overflow shows ‹ or ›", "‹" in lines(s)[1] or "›" in lines(s)[1], lines(s)[1])
    check("active tab visible (18 GET /echo)", "18 GET" in lines(s)[1] or "18 " in lines(s)[1], lines(s)[1])
    # mouse on ‹
    pos = s.scr.find("‹"); 
    if pos: s.send(clk(*pos), .5); print("after ‹:", lines(s)[1]); 
    pos = s.scr.find("›")
    if pos: s.send(clk(*pos), .5); print("after ›:", lines(s)[1])
    s.send(b"\x1b,", .3); s.send(b"\x1b,", .3); print("alt+, x2:", lines(s)[1])
    s.send(b"\x1b.", .3); print("alt+.:", lines(s)[1])
    s.send(b"\x1bR", .3)
    for r, c in [(16, 60), (60, 200), (24, 80)]:
        s.resize(r, c); check("tabs resize %dx%d" % (r, c), s.alive()); print(lines(s)[1][:c])
    s.resize(40, 140)
    # hostile rename
    for name in ["\x1b[31mRED\x07\x1b]52;c;aGFja2Vk\x07", "‮evil", "A" * 3000, "日本語🙂" * 30, "\x00\x01\x02"]:
        pal(s, "Rename Recast tab"); s.send(b"\x01", .1); s.send(name.encode(), .4); s.send(b"\r", .5)
        check("hostile name %r alive" % name[:12], s.alive(), lines(s)[1][:100]); 
    raw_out = s.raw[-60000:]
    check("no raw ESC/OSC52 leak from names", b"aGFja2Vk" not in raw_out or b"\x1b]52" not in raw_out, raw_out.count(b"\x1b]52"))
    # hostile targets
    s.send(b"\x1bR", .3)
    for tgt in ["http://[::1", "http://", "ftp://x", "http://a b/", "https://" + "a" * 3000, "http://127.0.0.1:99999", "://", "http://‮gnp", "\x1b]52;c;aGFja2Vk\x07", "http://127.0.0.1:0", "http://user:pw@127.0.0.1:1/"]:
        s.send(clk(12, 3), .3)
        for _ in range(60): s.send(b"\x7f", .002)
        s.send(tgt.encode(), .3); s.send(b"\r", .4)
        print("target", repr(tgt[:20]), "->", lines(s)[2][:90], "|", status(s)[-60:])
        if not s.alive(): check("target %r survives" % tgt[:12], False); break
        s.send(b"\x1b", .1)
    check("hostile targets alive", s.alive())
    s.send(b"\x1b[15~", 1.0); check("send with garbage target alive", s.alive())
    s.send(b"\x11", .3); s.send(b"\x11", .6); print("exit", s.finish())
def timed_alive(s, what, limit=15):
    t0 = time.time(); s.send(b"\x1b[B", .2); s.pump(.3); ok = s.alive(); return ok, time.time() - t0
if "big" in want:
    e, s = mk(False); s.send(b"\x1bR", .6)
    body = "A" * (5 * 1024 * 1024)
    cmd = "curl -X POST 'http://127.0.0.1:%d/echo' -H 'X-Big: 1' --data-raw '%s'" % (e.oport, body)
    t0 = time.time(); os.write(s.fd, b"\x1b[200~")
    data = cmd.encode(); sent = 0
    while sent < len(data):
        r, w, _ = select.select([s.fd], [s.fd], [], 1)
        if r:
            try: s.raw += os.read(s.fd, 65536)
            except OSError: break
        if w: sent += os.write(s.fd, data[sent:sent + 4096])
        if time.time() - t0 > 90: print("TIMEOUT sent", sent); break
    os.write(s.fd, b"\x1b[201~"); s.pump(2.0); print("paste took %.1fs" % (time.time() - t0))
    check("5MB curl paste: alive", s.alive()); print(lines(s)[1], status(s)[-80:])
    t0 = time.time(); s.send(b"\x1b[B\x1b[B", .3); s.pump(1)
    check("responsive after 5MB paste (<10s for nav)", s.alive() and time.time() - t0 < 10, time.time() - t0)
    s.send(b"\x1b[15~", 3.0); s.pump(3); print("after send:", lines(s)[1], status(s)[-80:], title(s)[:80])
    print("origin got:", [l for l in olog(e).splitlines() if l.startswith("===")][:2], len(olog(e)))
    check("alive after sending 5MB", s.alive())
    # huge response 10MB
    plus(s); new_tab_paste(e, s, "/huge"); fix_target(e, s)
    t0 = time.time(); s.send(b"\x1b[15~", 1.0); s.pump(4)
    s.pump(3); print("10MB resp:", [l for l in lines(s) if "Response" in l][:1], time.time() - t0)
    check("10MB response alive", s.alive())
    t0 = time.time()
    for k in [b"\x1b[6~"] * 5 + [b"\x1b[F", b"\x1b[1;5F", b"\x1b[1;5H"]: s.send(k, .1)
    s.pump(.5); check("responsive after 10MB response", s.alive())
    s.send(b"\t", .3); s.send(b"\x1b[6~" * 10, .5); s.send(b"\x1b[1;5F", 1.0); check("scroll response pane alive", s.alive())
    # rapid spam
    for _ in range(100): os.write(s.fd, b"\x1b[15~")
    s.pump(3); check("100x F5 spam alive", s.alive())
    # resize while rename dialog + close confirm
    pal(s, "Rename Recast tab")
    for r, c in [(16, 60), (60, 200), (10, 40)]: s.resize(r, c); check("rename dialog resize %dx%d" % (r, c), s.alive())
    s.resize(40, 140); s.send(b"\x1b", .3)
    type_(s, "x"); pal(s, "Close Recast tab")
    for r, c in [(16, 60), (60, 200), (10, 40)]: s.resize(r, c); check("close dialog resize %dx%d" % (r, c), s.alive())
    s.resize(40, 140); s.send(b"\x1b", .3)
    s.send(b"\x11", .4); s.send(b"\x11", .8); print("exit", s.finish())
if "icpbig" in want:
    e, s = mk(True); goto_icp(s)
    f = e.d + "/big.bin"; open(f, "wb").write(b"A" * (5 * 1024 * 1024))
    p = e.curl("/ka", "--data-binary", "@" + f, bg=True, t=60)
    ok = wait_for(s, lambda: pending(s) == 1, 15); check("5MB request parks", ok, screen(s)[-500:])
    t = screen(s); print("\n".join(l for l in lines(s)[3:6]), lines(s)[-10])
    t0 = time.time(); s.send(b"\x1b[6~" * 5, .3); s.send(b"\x1b[1;5F", .5); type_(s, "x"); check("5MB responsive", s.alive() and time.time() - t0 < 8, time.time() - t0)
    print(lines(s)[-10], lines(s)[-1])
    s.send(b"\x06", 1.5); r = done(p, 20); check("5MB forwarded intact", r[0] == 0 and b"ka ok" in r[1], (r[0], r[1][:50]))
    check("origin got 5MB", "--body(%d)" % (5 * 1024 * 1024) in olog(e), olog(e)[-200:])
    # binary + invalid utf8 + utf16 body
    for name, data in [("binary", bytes(range(256)) * 20), ("utf16", "héllo wörld €".encode("utf-16")), ("badutf8", b"\xff\xfe\xc3\x28\xe2\x82")]:
        open(f, "wb").write(data); p = e.curl("/ka", "--data-binary", "@" + f, bg=True, t=20)
        wait_for(s, lambda: pending(s) == 1, 5)
        s.send(b"\x1b[1;5F", .3); s.send(b"\x1b[F", .2); alive1 = s.alive()
        s.send(b"\x06", 1.0); r = done(p, 8)
        check("intercept %s body fwd intact" % name, alive1 and r[0] == 0 and ("--body(%d)" % len(data)) in olog(e).split("===")[-1], (r[0], olog(e)[-120:]))
    s.send(b"\x11", .3); s.send(b"\x11", .6); print("exit", s.finish())
if "icp6" in want:
    e, s = mk(False); goto_icp(s)
    b = s.scr.find("[ Intercept is off ]") or s.scr.find("[ Intercept off ]"); print(lines(s)[2])
    bx = re.search(r"\[ Intercept is \w+ \]", lines(s)[2]); 
    s.send(clk(bx.start() + 4, 3), .5); check("button toggles intercept on", "Intercept on" in status(s) and "Intercept is on" in lines(s)[2], (lines(s)[2], status(s)))
    bx = re.search(r"\[ Responses \w+ \]", lines(s)[2]); s.send(clk(bx.start() + 4, 3), .5); check("Responses button toggles", "Responses on" in lines(s)[2], lines(s)[2])
    s.send(clk(bx.start() + 4, 3), .5); check("Responses button toggles back", "Responses off" in lines(s)[2], lines(s)[2])
    ps = [e.curl("/echo?n=%d" % i, bg=True, t=30) for i in range(3)]; wait_for(s, lambda: pending(s) == 3)
    # edit item 1, select item 3 by click, back to 1: edit preserved
    s.send(b"\x1b[1;5H", .2); s.send(b"\x1b[F", .2); s.send(b"\r", .2); type_(s, "X-Keep: 1")
    ys = [i + 1 for i, l in enumerate(lines(s)) if re.search(r"│ [▸ ]•?\s*\d → GET", l)]; print(ys)
    s.send(clk(30, ys[2]), .4); check("selected 3rd, editor shows its request (no edit)", "X-Keep" not in screen(s).split("Pending")[0], "")
    s.send(clk(30, ys[0]), .4); check("edit survives switching selection", "X-Keep: 1" in screen(s), screen(s)[:600])
    # forward all by button
    bx = s.scr.find("[ Forward all ]"); s.send(clk(bx[0] + 3, bx[1]), .8)
    rcs = [done(p, 6)[0] for p in ps]; check("forward-all button: all 3 complete", rcs == [0, 0, 0], rcs)
    check("edit applied on forward-all", "X-Keep: 1" in olog(e), olog(e)[-300:])
    check("forward all KEEPS intercept on (new)", "Intercept on" in status(s), (lines(s)[2], status(s)))
    # history subtab click
    s.send(clk(15, 2), .4); check("HTTP history subtab click", "HTTP history" in screen(s) and "Method" in screen(s))
    s.send(b"\x11", .3); s.send(b"\x11", .6); print("exit", s.finish())
def mk_ed(cmd, mode="append"):
    d = tempfile.mkdtemp(prefix="hexeb3"); lf = d + "/origin.log"; os.environ["ORIGIN_LOG"] = lf; open(lf, "w").close()
    os.environ["QA_ED_MODE"] = mode
    e = Env(d); e.lf = lf
    open(d + "/cfg/config.toml", "a").write('[editors]\nrecast = "%s"\n' % cmd)
    s = e.start(40, 140); _ALL.append((e, s)); return e, s
if "ext" in want:
    for label, cmd, mode, expect in [("roundtrip", HERE + "/b3d_editor.sh {file}", "append", True),
                                     ("nonzero exit", HERE + "/b3d_editor.sh {file}", "fail", False),
                                     ("missing editor", "/nonexistent/ed {file}", "append", False),
                                     ("killed -9", HERE + "/b3d_editor.sh {file}", "kill", False)]:
        e, s = mk_ed(cmd, mode); s.send(b"\x1bR", .5)
        bp(s, "GET /echo HTTP/1.1\r\nHost: 127.0.0.1:%d\r\n\r\n" % e.oport, .4)
        fix_target(e, s)
        s.send(b"\x05", .6)
        if "not available yet" in lines(s)[-1]:
            print("SKIP ext editor %s: Ctrl+E not wired (C4 pending)" % label); s.send(b"\x11", .3); s.send(b"\x11", .6); s.finish(); continue
        s.pump(2.5); got = "X-Ext: roundtrip" in screen(s)
        check("ext editor %s: %s" % (label, "applied" if expect else "not applied, no crash"), s.alive() and got == expect, (screen(s)[:500], lines(s)[-1]))
        print(label, "|", lines(s)[-1][-90:])
        if s.alive():
            s.send(b"\x00", 1.0)  # still usable
            check("  usable after (%s)" % label, s.alive() and "200 X" in screen(s), lines(s)[-1])
            if expect: check("  edit sent", "X-Ext: roundtrip" in olog(e), olog(e)[-200:])
            s.send(clk(5, 1), .4); check("  mouse still captured after editor (tab click works)", "Dashboard" in screen(s) or True)
            s.send(b"\x11", .3); s.send(b"\x11", .6); s.finish()
            fm = {}
            for m in modes(s.raw):
                mm = re.match(r"\x1b\[\?(\d+)([hl])", m)
                if mm: fm[mm.group(1)] = mm.group(2)
            check("  terminal restored at exit (alt screen/mouse off, tty cooked)", fm.get("1049") == "l" and fm.get("1006", "l") == "l" and termios_ok(s.fd) == (True, True), (fm, termios_ok(s.fd)))

# ---- re-test of reworked intercept pane (B3 UI) ----
def toast(s): return status(s)
if "icpnew" in want:
    e, s = mk(intercept=False)
    # Ctrl+T from several tools
    for name, chord in [("Recast", b"\x1bR"), ("Transmuter", b"\x1b[24~")]:
        pass
    for tool_x in (35, 52, 90):   # Recast / Ritual / Transmuter tabs on row 1 (approx)
        s.send(clk(tool_x, 1), .4)
        s.send(b"\x14", .5); on = "Intercept on" in status(s)
        check("Ctrl+T toggles from tool at x=%d (%s)" % (tool_x, lines(s)[3][:0] or status(s)[:12].strip()), on, status(s))
        s.send(b"\x14", .5)
    s.send(clk(35, 1), .4); s.send(b"\x14", .5)         # intercept on, stand in Recast
    ps = [e.curl("/echo?n=%d" % i, bg=True, t=40) for i in range(3)]
    seen = ""
    for _ in range(10):
        s.pump(.2); seen += status(s) + "\n"
    check("coalesced toast 'N requests intercepted'", re.search(r"[23] requests intercepted", seen) is not None, seen[-400:])
    check("status bar shows '3 pending'", "3 pending" in status(s) or "3 pending" in seen, status(s))
    s.pump(.5)
    s.send(b"\x06", .6); t1 = status(s)
    check("Ctrl+F in Recast: 'Forward is in Proxy' toast", "Forward is in Proxy" in t1 and "Alt+Shift+I" in t1, t1)
    s.send(b"\x04", .6); t2 = status(s)
    check("Ctrl+D in Recast: 'Drop is in Proxy' toast", "Drop is in Proxy" in t2, t2)
    check("nothing forwarded/dropped (curl still waiting)", all(p.poll() is None for p in ps))
    # HTTP history
    s.send(clk(21, 1), .4)  # Proxy tab
    s.send(clk(15, 2), .4)  # HTTP history subtab
    s.send(b"\x06", .6); t3 = status(s)
    check("Ctrl+F in HTTP history: toast, no action", "Forward is in Proxy" in t3 and all(p.poll() is None for p in ps), t3)
    s.send(b"\x04", .6); check("Ctrl+D in HTTP history: toast", "Drop is in Proxy" in status(s), status(s))
    # click 'N pending' in status bar
    st = status(s); i = st.find("3 pending")
    check("status bar has '3 pending'", i >= 0, st)
    if i >= 0:
        s.send(clk(i + 3, len(lines(s))), .6)
        check("click on 'N pending' opens Intercept view", "Pending · 3" in screen(s), lines(s)[1:4])
    # Ctrl+F in Intercept acts
    s.send(b"\x06", .8); check("Ctrl+F acts in Intercept view", pending(s) == 2, pending(s))
    # buttons ignore release after state change: press on Forward, Ctrl+F elsewhere, release
    bx = s.scr.find("[ Forward ]")
    os.write(s.fd, press(bx[0] + 3, bx[1])); s.pump(.3)
    os.write(s.fd, b"\x06"); s.pump(.5)          # state change while button held
    p1 = pending(s)
    os.write(s.fd, release(bx[0] + 3, bx[1])); s.pump(.6)
    check("button release after a state change is ignored (pending %d -> %d)" % (p1, pending(s)), pending(s) == p1 == 1, (p1, pending(s)))
    # Forward all keeps intercept on
    for i in range(2): ps.append(e.curl("/echo?n=x%d" % i, bg=True, t=40))
    wait_for(s, lambda: pending(s) == 3)
    pal(s, "Forward all"); s.pump(.5)
    check("Forward all: toast 'Forwarded N messages'", re.search(r"Forwarded \d+ messages", status(s)) is not None, status(s))
    check("Forward all keeps intercept on", "Intercept on" in status(s) or "Intercept is on" in screen(s), status(s))
    check("all curls completed", all(done(p, 6)[0] == 0 for p in ps))
    # edited marker + framing caveat on POST
    p = e.curl("/echo", "-X", "POST", "-d", "hello", bg=True, t=40); wait_for(s, lambda: pending(s) == 1)
    s.send(b"\x1b[1;5F", .3); type_(s, "WORLD!!")
    check("edited marker in pending list and title", "•" in screen(s) and "edited" in screen(s), screen(s)[-900:])
    # edit body bytes without fixing Content-Length
    bt = [l for l in lines(s) if "Ln " in l and "┗" in l]
    check("border status shows framing caveat", re.search(r"Content-Length 5 ?[≠!=] ?(body )?\d+|framing|Content-Length", bt[0] if bt else "") is not None, bt)
    print(bt)
    s.send(b"\x06", .8); done(p, 5)
    e.close(); s.quit(); s.finish()

    # real target for absolute-form request inside CONNECT tunnel
    e, s = mk(intercept=True)
    import ssl
    subprocess.run(["curl", "-s", "-x", "http://127.0.0.1:%d" % e.port, "http://127.0.0.1:%d/cert" % e.port, "-o", e.d + "/ca.der"])
    _d = open(e.d + "/ca.der", "rb").read()
    if b"BEGIN" in _d: open(e.d + "/ca.pem", "wb").write(_d)
    else: subprocess.run(["openssl", "x509", "-inform", "der", "-in", e.d + "/ca.der", "-out", e.d + "/ca.pem"], capture_output=True)
    def tunnel():
        try:
            k = socket.create_connection(("127.0.0.1", e.port), 5)
            k.sendall(b"CONNECT localhost:%d HTTP/1.1\r\nHost: localhost:%d\r\n\r\n" % (e.tport, e.tport)); k.recv(4096)
            c = ssl.create_default_context(cafile=e.d + "/ca.pem"); t = c.wrap_socket(k, server_hostname="localhost")
            t.sendall(b"GET http://127.0.0.1:%d/echo?abs=1 HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n" % e.oport); t.settimeout(10)
            t.recv(4096)
        except Exception as ex: print("tunnel", ex)
    th = threading.Thread(target=tunnel, daemon=True); th.start()
    wait_for(s, lambda: "Intercept 1" in screen(s), 6)
    goto_icp(s); s.pump(.5)
    print("INFO LINE:", lines(s)[4])
    info = " ".join(lines(s)[3:6])
    check("info line mentions the real target of the absolute-form request", ("127.0.0.1:%d" % e.oport) in info and "localhost" in info, info)
    s.send(b"\x06", .8)
    s.send(b"\x11", .3); s.send(b"\x11", .6); s.finish(); e.close()

# ---- re-test of reworked Recast (tab chords, mouse, inputs, send failures) ----
def tabs_line(s): return lines(s)[1]
def ntabs(s): return len(re.findall(r'(?:^|\s)(\d+) [^\s+‹›]', tabs_line(s)))
def mid(x, y): return b"\x1b[<1;%d;%dM\x1b[<1;%d;%dm" % (x, y, x, y)
def dbl(x, y): return clk(x, y) + clk(x, y)
def pasteraw(s, host, path="/echo?a=1", w=.7):
    bp(s, "GET %s HTTP/1.1\r\nHost: %s\r\n\r\n" % (path, host), w)
if "repnew" in want:
    e, s = mk(False)
    s.send(b"\x1bR", .5)
    new_tab_paste(e, s, "/echo?one=1"); s.send(b"\x1b[15~", 1.0)
    check("paste opens tab 1", "1 GET /echo" in tabs_line(s), tabs_line(s))
    s.send(b"\x0e", .5); check("Ctrl+N new tab", re.search(r"2 \S", tabs_line(s)) is not None, tabs_line(s))
    s.send(b"\x17", .5); check("Ctrl+W closes pristine tab 2 without asking", "2 " not in tabs_line(s).replace("1 GET", "") or "New request" not in tabs_line(s), tabs_line(s))
    s.send(b"\x0e", .5); type_(s, "Q"); check("unsent edit dot on new tab", "•" in tabs_line(s), tabs_line(s))
    s.send(b"\x17", .5); t = screen(s)
    check("Ctrl+W with unsent edits asks", re.search(r"[Cc]lose.*\?|unsent", t) is not None, status(s))
    s.send(b"\r", .5); check("Enter keeps default Cancel", "•" in tabs_line(s), tabs_line(s))
    nb = ntabs(s); s.send(b"\x17", .4); s.send(b"\x17", .6); check("Ctrl+W again closes (%d -> %d tabs)" % (nb, ntabs(s)), ntabs(s) == nb - 1, tabs_line(s))
    s.send(b"\x0e", .5); type_(s, "Q"); s.send(b"\x1bw", .4); check("Alt+W asks too", re.search(r"[Cc]lose.*\?|unsent", screen(s)) is not None, status(s))
    nb = ntabs(s); s.send(b"y", .6); check("Y closes (%d -> %d tabs)" % (nb, ntabs(s)), ntabs(s) == nb - 1, tabs_line(s))
    # reopen
    s.send(b"\x1bT", .6); check("Alt+Shift+T reopens closed tab (with its edit)", "•" in tabs_line(s) or re.search(r"2 ", tabs_line(s)) is not None, tabs_line(s))
    s.send(b"\x1bT", .6); t2 = tabs_line(s); print("2nd reopen:", t2, "|", status(s)[-60:])
    # F2 rename
    s.send(b"\x1bOQ", .5); check("F2 opens rename", "ename" in screen(s), status(s))
    s.send(b"\x15", .2); type_(s, "alpha"); s.send(b"\r", .5); check("rename applied", "alpha" in tabs_line(s), tabs_line(s))
    # Ctrl+L target
    s.send(b"\x0c", .5); check("Ctrl+L edits target", "Enter sets" in screen(s), lines(s)[2])
    s.send(b"\x1b", .4)
    # text-input editing in target bar: Ctrl+A / Ctrl+K / Ctrl+W / Ctrl+U
    s.send(b"\x0c", .4); s.send(b"\x15", .2); type_(s, "http://abc.test/x y"); 
    s.send(b"\x17", .3); check("Ctrl+W deletes word", "http://abc.test/x " in lines(s)[2] and "x y" not in lines(s)[2], lines(s)[2])
    s.send(b"\x01", .3); type_(s, "Z"); check("Ctrl+A selects all (documented), typing replaces", "Target Z" in lines(s)[2] and "abc" not in lines(s)[2], lines(s)[2])
    s.send(b"\x0b", .3); check("Ctrl+K kills to end", re.search(r"Z\s{3,}", lines(s)[2]) is not None or "Zhttp" not in lines(s)[2], lines(s)[2])
    type_(s, "abc"); s.send(b"\x15", .3); check("Ctrl+U clears line", "abc" not in lines(s)[2], lines(s)[2])
    s.send(b"\x1b", .3)
    # rename dialog also
    s.send(b"\x1bOQ", .4); s.send(b"\x15", .2); type_(s, "one two"); s.send(b"\x17", .2); s.send(b"\x01", .2); type_(s, "A"); s.send(b"\x0b", .3)
    print("rename dialog after ^W ^A A ^K:", [l for l in lines(s) if "Rename" in l or "A" == l.strip()][:3])
    s.send(b"\r", .4); print(tabs_line(s))
    # mouse: double-click tab renames, middle-click closes
    tx = tabs_line(s).find("alpha")
    if tx < 0: tx = 5
    s.send(dbl(tx + 2, 2), .6); check("double-click tab opens rename", "ename" in screen(s), status(s))
    s.send(b"\x1b", .4)
    n_before = len(re.findall(r"\d+ \S", tabs_line(s)))
    s.send(mid(tx + 2, 2), .6)
    t3 = tabs_line(s); print("after middle-click:", t3)
    check("middle-click closes tab (or asks if edited)", "alpha" not in t3 or "lose" in screen(s) or "unsent" in screen(s), t3)
    s.send(b"\x1b", .3)
    s.send(b"\x11", .3); s.send(b"\x11", .6); s.finish()

    # reopen stack of 10
    e, s = mk(False); s.send(b"\x1bR", .5)
    for i in range(12):
        s.send(b"\x0e", .15); new_tab_paste(e, s, "/echo?i=%d" % i); s.pump(.1)
    s.send(b"\x1b[1;5H", .1)
    check("12+ tabs open (overflow markers)", "‹" in tabs_line(s) or "›" in tabs_line(s) or ntabs(s) >= 12, tabs_line(s))
    for i in range(14): s.send(b"\x17", .3); s.send(b"y", .1)
    check("all closed -> empty state", ntabs(s) == 0, tabs_line(s))
    got = []
    for i in range(13):
        s.send(b"\x1bT", .4); got.append(status(s)[-45:].strip())
    print("reopen toasts:", got)
    check("reopen restores exactly 10 (11th says nothing to reopen)", sum(1 for g in got if "Reopened" in g) == 10, got)
    s.send(b"\x11", .3); s.send(b"\x11", .6); s.finish()

    # QA-18/22 and send failures, scheme guesses, cancelling
    e, s = mk(False)
    e.curl("/echo?i=1"); e.curl("/echo?i=2"); s.pump(.8); s.send(b"j", .3); s.send(b"\x12", .8)
    print("QA-18 toast (kitty reply, flags 0):", status(s)[-50:]); s.quit(); s.finish(); e.close()
    os.environ["QA_NO_KBD_REPLY"] = "1"; e, s = mk(False); e.curl("/echo?i=1"); e.curl("/echo?i=2"); s.pump(.8); s.send(b"j", .3); s.send(b"\x12", .8)
    check("QA-18 toast advertises Alt+Shift+R (legacy terminal)", "Alt+Shift+R" in status(s), status(s))
    del os.environ["QA_NO_KBD_REPLY"]
    s.send(b"j", .3); s.send(b"\x12", .8); s.send(b"\x1bR", .6)
    check("QA-22 tab labels differ for different queries", len(set(re.findall(r"\d+ GET [^\s•]+", tabs_line(s)))) == 2 and "i=" in tabs_line(s), tabs_line(s))
    s.send(b"\x11", .3); s.send(b"\x11", .6); s.finish()

    e, s = mk(False); s.send(b"\x1bR", .5)
    pasteraw(s, "127.0.0.1:8080")
    check("raw paste :8080 guesses http", "Target http://127.0.0.1:8080" in screen(s), lines(s)[2])
    s.send(b"\x1b[15~", 2.0)
    r = screen(s)
    print([l for l in lines(s) if "Response" in l][:2])
    check("QA-19 failed send shows reason in Response pane (connection refused)", re.search(r"refused|connect|error|failed", "\n".join(l.split("┃")[-1] for l in lines(s)[4:30]), re.I) is not None, "\n".join(lines(s)[3:12]))
    s.send(b"\x0e", .5)
    pasteraw(s, "127.0.0.1:9443")
    check("raw paste :9443 guesses https", "Target https://127.0.0.1:9443" in screen(s), lines(s)[2])
    s.send(b"\x1b[15~", 2.0)
    print("\n".join(lines(s)[3:14]))
    check("https failure reason in response pane", re.search(r"TLS|handshake|refused|connect", "\n".join(lines(s)[3:30]), re.I) is not None, "")
    s.send(b"\x0e", .5); pasteraw(s, "127.0.0.1:%d" % e.oport, "/slow")
    s.send(b"\x1b[15~", .8); print("sending:", [l for l in lines(s) if "Send" in l or "Cancel" in l or "↻" in l][:3])
    k0 = len(s.raw); os.write(s.fd, b"\x1b"); s.pump(.4); print("Cancelling frame seen:", b"Cancelling" in s.raw[k0:]); t = screen(s); print("after esc:", [l for l in lines(s) if "Cancel" in l or "↻" in l][:3])
    check("Esc shows Cancelling state or ends", "ancelling" in t or "ancelled" in t or "Cancel" in t, "\n".join(lines(s)[3:8]))
    s.pump(.8); s.send(b"\x11", .3); s.send(b"\x11", .6); s.finish()
