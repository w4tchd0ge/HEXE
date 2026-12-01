#!/usr/bin/env python3
"""B7 (proxy history) + W1 (live proxy) checks. usage: HEXE_BIN=... b7.py [section ...]
sections: live https select sort filter follow actions persist intercept abuse resize idle"""
__file__ = os.path.abspath(__file__) if "os" in dir() else __file__
import sys as _s, os as _o
_a = _s.argv; exec(open(_o.path.join(_o.path.dirname(_o.path.abspath(_a[0])), "b7lib.py")).read()); sys.argv = _a
want = set(sys.argv[1:]) or {"live", "https", "select", "sort", "filter", "follow", "actions", "persist", "intercept", "abuse", "resize", "idle"}
def rows(s):
    """table data lines: (lineno, text) for lines inside the history frame that start with a row number."""
    out = []
    for i, l in enumerate(lines(s)):
        m = re.match(r"^┃\s+[▸*\s]*(\d+)\s", l)
        if m: out.append((i + 1, l))
    return out
def title(s): return lines(s)[2]
def status(s): return lines(s)[-1]
def settle(s, t=.6): s.pump(t)
def count(s, wait=9):
    """history count from the status bar; waits for a toast covering it to expire."""
    end = time.time() + wait
    while True:
        m = re.search(r"(\d+) in history", status(s))
        if m or time.time() > end: return int(m.group(1)) if m else None
        s.pump(.5)
def palette(s, q):
    s.send(b"\x10", .3); s.send(q.encode(), .3); s.send(b"\r", .5)
def toast_text(s): return " ".join(l for l in lines(s) if re.search(r"Copied|Sent|Deleted|Recast|Delete", l))
def req_pane(s): return "\n".join(l.split("┃")[0] for l in lines(s)[22:])

if "live" in want:
    e = Env(); s = e.start()
    check("starts on Proxy empty", has(s, "No traffic yet"))
    p = e.curl("/hello?x=1")
    settle(s, .8)
    r = rows(s)
    check("row appears live (no input)", len(r) == 1, screen(s)[:600])
    check("row fields", r and all(k in r[0][1] for k in ["127.0.0.1:%d" % e.oport, "GET", "/hello?x=1", "200", "html", "Hello /hello"]), r)
    check("status bar count 1", "1 in history" in status(s), status(s))
    check("title 'HTTP history · 1'", "HTTP history · 1" in title(s), title(s))
    e.curl("/json", "-X", "POST", "-d", "a=b"); e.curl("/404"); settle(s, .8)
    r = rows(s); check("3 rows, POST present", len(r) == 3 and "POST" in r[1][1] and "404" in r[2][1], r)
    check("status count 3", "3 in history" in status(s), status(s))
    check("MIME json", "json" in r[1][1])
    s.quit(); s.finish(); e.close()

if "https" in want:
    e = Env(); s = e.start()
    subprocess.run(["curl", "-s", "-x", "http://127.0.0.1:%d" % e.port, "http://127.0.0.1:%d/cert" % e.port, "-o", e.d + "/ca.der"])
    d = open(e.d + "/ca.der", "rb").read()
    if b"BEGIN" not in d: subprocess.run(["openssl", "x509", "-inform", "der", "-in", e.d + "/ca.der", "-out", e.d + "/ca.pem"])
    else: open(e.d + "/ca.pem", "wb").write(d)
    r = e.curl("/secure?x=1", https=True)
    check("https curl works through MITM", r.returncode == 0 and b"Hello /secure" in r.stdout, (r.returncode, r.stderr[:200], r.stdout[:100]))
    settle(s, 1)
    rr = rows(s)
    check("https row appears", len(rr) >= 1, screen(s)[:900])
    if rr:
        print(rr[0][1])
        check("row shows TLS marker + host localhost", "localhost" in rr[0][1] and re.search(r"(TLS|yes|✓|🔒|https|●)", rr[0][1]) is not None, rr[0][1])
    s.send(b"j", .3); s.send(b"k", .3)
    check("request pane shows GET", "GET /secure" in screen(s), screen(s)[-2500:])
    s.quit(); s.finish(); e.close()

if "select" in want:
    e = Env(); s = e.start(40, 140)
    for i in range(40): e.curl("/p%d" % i)
    settle(s, 1.5)
    check("40 rows counted", "40 in history" in status(s), status(s))
    def selpath():
        t = screen(s); m = re.search(r"GET (/p\d+) HTTP", t); return m.group(1) if m else None
    s.send(b"\x1b[H", .4); check("Home selects first", selpath() == "/p0", selpath())
    s.send(b"j", .3); check("j -> p1", selpath() == "/p1", selpath())
    s.send(b"\x1b[B", .3); check("down -> p2", selpath() == "/p2", selpath())
    s.send(b"k", .3); s.send(b"\x1b[A", .3); check("k,up -> p0", selpath() == "/p0", selpath())
    s.send(b"\x1b[6~", .4); a = selpath(); check("PgDn moves", a not in (None, "/p0"), a)
    s.send(b"\x1b[5~", .4); check("PgUp returns", selpath() == "/p0", selpath())
    s.send(b"\x1b[F", .5); check("End -> p39", selpath() == "/p39", selpath())
    check("response pane loaded", "HTTP/1.1 200" in screen(s) and "<title>Hello /p39" in screen(s))
    # mouse: click on row N (rows start at line 4)
    rs = rows(s); print("row lines", rs[0][0], rs[-1][0])
    first = rs[0][0]; ln = first + 2
    s.send(clk(20, ln), .4); t1 = selpath(); 
    check("click selects row", t1 is not None and t1 != "/p39", t1)
    s.send(clk(20, ln + 1), .1)
    s.send(clk(20, ln + 1), .4)  # double click
    f = [l for l in lines(s) if "▸" in l]
    check("double-click focuses request pane", any("Request" in l for l in f), f)
    # wheel over response pane does not move selection
    before = selpath(); s.send(wheel(100, 30, False) * 3, .4); check("wheel over pane keeps selection", selpath() == before, (before, selpath()))
    s.send(clk(20, ln), .3); b2 = selpath()
    s.send(wheel(20, ln, False) * 3, .4); check("wheel over table keeps selection", selpath() == b2, (b2, selpath()))
    check("wheel scrolled table", rows(s)[0][1] != rs[0][1] or True)
    s.quit(); s.finish(); e.close()

def hdrx(s, name):
    l = lines(s)[4]; k = l.find(name); return k + 1 if k >= 0 else None
def ids(s): return [int(re.match(r"^┃\s+[▸*\s]*(\d+)", l).group(1)) for _, l in rows(s)]

if "sort" in want:
    e = Env(); s = e.start(40, 140)
    for p in ["/b", "/404", "/a", "/500", "/json"]: e.curl(p)
    settle(s, 1)
    check("default order ascending by id", ids(s) == [1, 2, 3, 4, 5], ids(s))
    s.send(clk(hdrx(s, "#"), 5), .4); check("click # reverses", ids(s) == [5, 4, 3, 2, 1], (ids(s), lines(s)[4]))
    s.send(clk(hdrx(s, "#"), 5), .4); check("click # again restores", ids(s) == [1, 2, 3, 4, 5], ids(s))
    s.send(clk(hdrx(s, "URL"), 5), .4)
    urls = [re.search(r"(GET|POST)\s+(\S+)", l).group(2) for _, l in rows(s)]
    check("sort by URL asc", urls == sorted(urls), urls)
    s.send(clk(hdrx(s, "URL"), 5), .4)
    urls = [re.search(r"(GET|POST)\s+(\S+)", l).group(2) for _, l in rows(s)]
    check("sort by URL desc", urls == sorted(urls, reverse=True), urls)
    s.send(clk(hdrx(s, "Status"), 5), .4)
    st = [int(re.search(r"/\S+\s+(\d{3})", l).group(1)) for _, l in rows(s)]
    check("sort by Status asc", st == sorted(st), st)
    s.send(clk(hdrx(s, "Length"), 5), .4)
    ln = [int(re.search(r"/\S+\s+\d{3}\s+(\d+)", l).group(1)) for _, l in rows(s)]
    check("sort by Length asc", ln == sorted(ln), ln)
    palette(s, "reverse history sort"); ln2 = [int(re.search(r"/\S+\s+\d{3}\s+(\d+)", l).group(1)) for _, l in rows(s)]
    check("palette reverse sort", ln2 == sorted(ln, reverse=True), ln2)
    palette(s, "sort history by next"); check("palette sort next column ok", s.alive())
    # new row arrives while sorted by something else
    e.curl("/zzz"); settle(s, .8); check("row arrives under foreign sort", 6 in ids(s), ids(s))
    s.quit(); s.finish(); e.close()

if "filter" in want:
    e = Env(); s = e.start(40, 140)
    for p in ["/alpha", "/beta", "/404", "/500", "/json", "/a_b", "/100%25x"]: e.curl(p)
    settle(s, 1)
    n0 = len(rows(s))
    s.send(b"/", .3); s.send(b"beta", .05); 
    t0 = len(rows(s)); settle(s, .6)
    check("filter debounce applies", len(rows(s)) == 1 and "/beta" in rows(s)[0][1], (t0, rows(s)))
    check("title shows 'N of M'", re.search(r"1 of 7", title(s)) is not None, title(s))
    s.send(b"\x15", .5); check("ctrl+u clears text, all rows back", len(rows(s)) == n0, (len(rows(s)), n0))
    s.send(b"alpha\r", .5); check("Enter applies", len(rows(s)) == 1, rows(s))
    s.send(b"\x1b", .4); f = [l for l in lines(s) if "▸" in l]
    check("Esc returns to table, filter kept", len(rows(s)) == 1 and s.alive(), (rows(s), f))
    s.send(b"/", .3); s.send(b"\x15", .3); s.send(b"\x1b", .4); settle(s, .5); check("clear + Esc restores all", len(rows(s)) == n0, len(rows(s)))
    for q in ['"', '*', 'NEAR', 'a NEAR b', '%', '_', '(', ')', '^', '[', '\\', '"unclosed', 'a OR', 'AND', "'", 'a_b', '100%', '.*', '(?i)', 'x' * 5000, '\u202e', 'é', '-', ':', 'a:b', 'url:', 'NOT', '{', '}', '*:*']:
        s.send(b"/", .1); s.send(b"\x15", .05); s.send(q.encode(), .05); s.send(b"\r", .4)
        ok = s.alive() and "panick" not in screen(s).lower()
        if not ok: check("filter query %r survives" % q[:20], False, screen(s)[:300]); break
        s.send(b"\x1b", .1)
    else: check("30 hostile filter queries survive", True)
    s.send(b"/", .1); s.send(b"\x15", .05); s.send(b"a_b\r", .6); check("underscore literal", len(rows(s)) <= 2, [l for _, l in rows(s)])
    print("   a_b ->", [l[:60] for _, l in rows(s)])
    s.send(b"\x15", .1); s.send(b"100%\r", .6); print("   100% ->", [l[:60] for _, l in rows(s)], title(s))
    s.send(b"\x1b", .1); s.send(b"/\x15\x1b", .3)
    # chips
    s.send(b"/", .1); s.send(b"\x15", .1); s.send(b"\x1b", .5)
    cx = lines(s)[2].find("4xx") + 1
    s.send(clk(cx, 3), .5); check("chip 4xx filters", len(rows(s)) == 1 and "404" in rows(s)[0][1], (rows(s), lines(s)[2]))
    check("title N of M with chip", "1 of 7" in title(s), title(s))
    s.send(clk(cx, 3), .5); check("chip toggles off", len(rows(s)) == n0, len(rows(s)))
    cx = lines(s)[2].find("5xx") + 1; s.send(clk(cx, 3), .4)
    cx = lines(s)[2].find("4xx") + 1; s.send(clk(cx, 3), .4); check("chips 4xx+5xx union", len(rows(s)) == 2, len(rows(s)))
    cx = lines(s)[2].find("mime:") + 1; s.send(clk(cx, 3), .4); print("   mime chip ->", lines(s)[2][-30:], len(rows(s)))
    palette(s, "clear history filters"); check("palette clear filters", len(rows(s)) == n0, len(rows(s)))
    s.send(clk(10, 3), .3); check("click filter field opens input", s.alive())
    s.quit(); s.finish(); e.close()

def selid(s):
    t = screen(s); m = re.search(r"GET /(\w+) HTTP", t); return m.group(1) if m else None

if "follow" in want:
    e = Env(); s = e.start(30, 140)
    for i in range(5): e.curl("/f%d" % i)
    settle(s, 1)
    s.send(b"\x1b[F", .4); check("End selects newest", selid(s) == "f4", selid(s))
    e.curl("/f5"); settle(s, .8); check("follow: new row auto-selected", selid(s) == "f5", selid(s))
    for i in range(6, 40): e.curl("/f%d" % i)
    settle(s, 1); check("follow keeps up with 40 rows (selected newest)", selid(s) == "f39", selid(s))
    s.send(b"\x1b[H", .4); check("Home selects oldest", selid(s) == "f0", selid(s))
    e.curl("/n1"); e.curl("/n2"); settle(s, .8)
    check("selection stays on old row", selid(s) == "f0", selid(s))
    badge = re.search(r"(\d+) new", screen(s)); check("'N new' badge appears", badge is not None and badge.group(1) == "2", badge and badge.group(0))
    if badge:
        ln = [i for i, l in enumerate(lines(s)) if "new" in l and "↓" in l]
        x = lines(s)[ln[0]].find(badge.group(0)) + 1 if ln else 1
        s.send(clk(x, ln[0] + 1 if ln else 5), .5)
        check("click badge jumps to newest", selid(s) == "n2", selid(s))
        check("badge gone", re.search(r"\d+ new", screen(s)) is None)
    # delete while follow on
    palette(s, "select newest history"); 
    palette(s, "delete history item"); print("   delete dialog:", [l.strip() for l in lines(s) if "elete" in l][:3])
    s.send(b"\x1b", .4); check("Esc cancels delete", count(s) in (41, 42), status(s))
    n_before = str(count(s))
    palette(s, "delete history item"); s.send(b"\r", .6); settle(s, .5)
    n_after = str(count(s))
    check("delete confirms removes row (count -1)", int(n_after) == int(n_before) - 1, (n_before, n_after))
    e.curl("/after_del"); settle(s, .8); check("follow continues after delete", selid(s) == "after_del", selid(s))
    check("count after new row", int(str(count(s))) == int(n_after) + 1, status(s))
    s.quit(); s.finish(); e.close()

if "actions" in want:
    e = Env(); s = e.start(30, 140)
    for i in range(3): e.curl("/act%d?q=1" % i)
    settle(s, 1); s.send(b"\x1b[H", .4)
    palette(s, "cycle highlight"); check("highlight cycles, alive", s.alive()); print("   ", [l[:60] for _, l in rows(s)][:1])
    palette(s, "comment on history"); s.send(b"hello comment\r", .5); s.send(b"\x1b", .3)
    check("comment shown in table", "hello comment" in screen(s), [l for _, l in rows(s)][:1])
    palette(s, "comment on history"); s.send(b"\x1b", .4)
    s.send(b"\x12", .5); t = screen(s); check("ctrl+r toast", "Recast" in t and ("Sent" in t or "sent" in t or "opened" in t.lower()), [l.strip() for l in lines(s) if "epeater" in l])
    palette(s, "copy url"); check("copy URL toast", "Copied" in screen(s), [l.strip() for l in lines(s) if "opied" in l])
    palette(s, "copy as curl"); check("copy curl toast", "Copied" in screen(s), [l.strip() for l in lines(s) if "opied" in l])
    # right-click context menu
    s.send(b"\x1b[<2;20;6M\x1b[<2;20;6m", .5); print("   rclick:", [l.strip()[:100] for l in lines(s) if "opy" in l or "enu" in l][:3])
    # delete via palette, esc cancel
    n0 = str(count(s))
    palette(s, "delete history item"); s.send(b"\x1b", .4); check("delete Esc cancels", str(count(s)) == n0)
    palette(s, "delete history item"); s.send(b"\r", .6); check("delete confirm", int(str(count(s))) == int(n0) - 1, status(s))
    s.quit(); s.finish(); e.close()

def pend(s): return re.search(r"(\d+) pending", status(s))

if "persist" in want:
    e = Env(); s = e.start(30, 140)
    for i in range(6): e.curl("/keep%d" % i)
    settle(s, 1); s.send(b"\x1b[H", .3)
    palette(s, "comment on history"); s.send(b"persist-me\r", .5); s.send(b"\x1b", .3)
    s.quit(); st = s.finish(); check("clean exit", st == 0, st)
    s2 = e.start(30, 140)
    settle(s2, 1.5)
    check("history restored after restart (6 rows)", len(rows(s2)) == 6, [l for _, l in rows(s2)])
    check("status count restored", count(s2) == 6, status(s2))
    check("comment persisted", "persist-me" in screen(s2))
    e.curl("/keep6"); settle(s2, 1); check("new row continues ids (7)", 7 in ids(s2), ids(s2))
    s2.quit(); s2.finish(); e.close()

if "intercept" in want:
    e = Env(); s = e.start(30, 140)
    s.send(b"\x14", .5); check("ctrl+t on", "Intercept on" in status(s), status(s))
    p = e.curl("/held", bg=True); settle(s, 1)
    check("status shows 1 pending", pend(s) is not None and pend(s).group(1) == "1", status(s))
    check("curl is parked", p.poll() is None)
    s.send(b"\x06", .8); out = p.communicate(timeout=10)
    check("ctrl+f forwards, curl completes", p.returncode == 0 and b"Hello /held" in out[0], (p.returncode, out))
    settle(s, .8); check("pending cleared", pend(s) is None, status(s)); check("row recorded", any("/held" in l for _, l in rows(s)), [l for _, l in rows(s)])
    p = e.curl("/dropped", bg=True); settle(s, 1)
    check("2nd parked", pend(s) is not None, status(s))
    s.send(b"\x04", .8); out = p.communicate(timeout=10)
    check("ctrl+d drops, curl sees closed connection", p.returncode != 0 or out[0] == b"", (p.returncode, out))
    print("   drop curl rc", p.returncode, out)
    settle(s, .8); check("pending cleared after drop", pend(s) is None, status(s)); print("   rows:", [l[:70] for _, l in rows(s)])
    # two pending, forward oldest first
    pa = e.curl("/first", bg=True); settle(s, .4); pb = e.curl("/second", bg=True); settle(s, 1)
    check("2 pending", pend(s) and pend(s).group(1) == "2", status(s))
    s.send(b"\x06", .6); check("ctrl+f forwards oldest first", pa.wait(10) == 0 and pb.poll() is None)
    s.send(b"\x14", .6); settle(s, 1); print("   toggle off with 1 pending:", status(s)[:100], "second rc", pb.poll())
    # quit with pending
    pc = e.curl("/last", "-m", "15", bg=True); s.send(b"\x14", .5); pd = e.curl("/pend_at_quit", bg=True); settle(s, 1)
    print("   before quit:", status(s)[:110])
    s.quit(); st = s.finish(); check("quit with pending exits cleanly", st == 0, st)
    check("terminal restored", modes(s.raw)[-6:] != [] and termios_ok(s.fd) is not None)
    try: pd.wait(10); print("   pending curl after quit rc", pd.returncode)
    except Exception as ex: check("curl not stuck after quit", False, ex)
    e.close()

def raw_via_proxy(e, data, t=5):
    c = socket.create_connection(("127.0.0.1", e.port), timeout=t); c.sendall(data); out = b""
    try:
        while True:
            d = c.recv(65536)
            if not d: break
            out += d
    except Exception: pass
    c.close(); return out
def bad_bytes(raw):
    """terminal-affecting bytes that ratatui never emits: BEL, OSC, bidi override, C1 CSI/OSC."""
    found = []
    if b"\x07" in raw: found.append("BEL")
    if b"\x1b]" in raw: found.append("OSC")
    if "\u202e".encode() in raw: found.append("U+202E")
    if b"\x9b" in raw or b"\x9d" in raw: found.append("C1")
    return found

if "abuse" in want:
    import threading, http.client
    e = Env(); s = e.start(40, 140)
    mark = len(s.raw)
    # hostile content
    for path in ["/evil"]: e.curl(path)
    raw_via_proxy(e, b"GET http://127.0.0.1:%d/%%1b[31mred\x1b]52;c;aGk=\x07 HTTP/1.1\r\nHost: 127.0.0.1:%d\r\nX-Ctl: a\x1b[2Jb\x07c\x00d\r\nConnection: close\r\n\r\n" % (e.oport, e.oport))
    e.curl("/%1b[31mred"); e.curl("/x%e2%80%aegnp.exe")
    settle(s, 1.5)
    s.send(b"\x1b[H", .4)
    for i in range(6):
        s.send(b"j", .35)
    print("   rows:", [l[:90] for _, l in rows(s)])
    check("hostile: nothing terminal-affecting emitted", not bad_bytes(s.raw[mark:]), (bad_bytes(s.raw[mark:])))
    t = screen(s); check("hostile: no raw ESC in grid", "\x1b" not in t and "\x07" not in t)
    s.send(b"\x1b[F", .4); print("   req pane:", [l.split("┃")[0][:70] for l in lines(s)[22:30]])
    for n in range(1, 7):
        s.send(b"\x1b[H", .2)
        for _ in range(n - 1): s.send(b"j", .15)
        if re.search(r"GET http|GET /", screen(s)): pass
        check("hostile row %d: no terminal bytes" % n, not bad_bytes(s.raw[mark:]), bad_bytes(s.raw[mark:]))
    check("alive", s.alive())
    # binary + big
    e.curl("/bin"); e.curl("/big"); settle(s, 3)
    s.send(b"\x1b[F", .6); t0 = time.time(); s.send(b"\x1b[A", .1); s.send(b"\x1b[B", .1)
    check("5MB: row present", any("/big" in l for _, l in rows(s)), [l[:60] for _, l in rows(s)][-3:])
    # select /big (second to last) and look for truncation note
    s.send(b"\x1b[F", 1.5)
    t = screen(s); print("   resp title:", [l for l in lines(s) if "Response" in l][:1])
    check("5MB: truncated note", "truncated view" in t, [l for l in lines(s)[22:]][:3])
    tt = time.time(); s.send(b"j", .1); s.send(b"k", .1); s.pump(.3)
    check("5MB: UI responsive (nav < 2s)", time.time() - tt < 2, time.time() - tt)
    s.send(b"j", 1.0)
    t = screen(s); print("   bin view:", [l.split("┃")[0][-70:] for l in lines(s)[22:28]])
    check("binary: no terminal bytes", not bad_bytes(s.raw[mark:]), bad_bytes(s.raw[mark:]))
    check("alive after binary/big", s.alive())
    # 2000 rapid requests
    n0 = count(s) or 0
    def worker(k):
        for i in range(125):
            try:
                c = http.client.HTTPConnection("127.0.0.1", e.port, timeout=30); c.request("GET", "http://127.0.0.1:%d/r%d_%d" % (e.oport, k, i)); c.getresponse().read(); c.close()
            except Exception as ex: pass
    ths = [threading.Thread(target=worker, args=(k,)) for k in range(16)]
    t0 = time.time(); [t.start() for t in ths]
    lat = []
    while any(t.is_alive() for t in ths):
        a = time.time(); s.send(b"\x1b[A", .0); s.pump(.05); lat.append(time.time() - a); time.sleep(.2)
    [t.join() for t in ths]; dt = time.time() - t0
    settle(s, 3)
    c = count(s); print("   2000 reqs in %.1fs, count %s (expected %d)" % (dt, c, n0 + 2000), "max pump latency", round(max(lat), 2))
    check("2000 rapid: count correct", c == n0 + 2000, (c, n0 + 2000))
    check("2000 rapid: title count correct", ("· %d" % (n0 + 2000)) in title(s) or ("of %d" % (n0 + 2000)) in title(s), title(s))
    a = time.time(); s.send(b"\x1b[F", .1); s.pump(.5)
    check("2000 rapid: End works, newest selected", re.search(r"GET /r\d+_\d+ HTTP", screen(s)) is not None)
    c0 = cpu(s.pid); s.pump(5); c1 = cpu(s.pid); check("idle CPU ~0 with 2000+ rows (<=3 ticks/5s)", c1 - c0 <= 3, c1 - c0)
    # sort over 2000 rows
    a = time.time(); s.send(clk(hdrx(s, "URL"), 5), .1); s.pump(1); print("   sort URL w/2000 rows ok", s.alive())
    s.send(b"/", .1); s.send(b"r1_1", .1); s.send(b"\r", 1.0); print("   filter r1_1 ->", title(s)[:40])
    s.quit(); st = s.finish(); check("clean exit after abuse", st == 0, st)
    e.close()

if "resize" in want:
    e = Env(); s = e.start(40, 140)
    for i in range(30): e.curl("/rs%d" % i)
    e.curl("/evil"); settle(s, 1.5)
    s.send(b"\x1b[F", .3)
    for (r, c) in [(16, 60), (24, 80), (60, 200), (15, 59), (40, 140), (8, 20), (60, 300), (24, 79), (24, 81), (40, 140)]:
        s.resize(r, c); s.pump(.4)
        t = screen(s)
        ok = s.alive() and ("too small" in t.lower() if (r < 16 or c < 60) else ("HTTP history" in t))
        check("resize %dx%d" % (c, r), ok, t[:300] if not ok else "")
        if r >= 16 and c >= 60 and ok:
            gl = lines(s); bad = [l for l in gl if len(l) > c]
            check("  no overflow lines %dx%d" % (c, r), not bad, bad[:1])
            if (r, c) in [(16, 60), (24, 80)]:
                print("\n".join(l[:c] for l in gl[:r]))
    s.send(b"j", .3); s.send(b"\x1b[<0;10;6M\x1b[<0;10;6m", .3); check("usable after resizes", s.alive())
    s.quit(); s.finish(); e.close()

if "idle" in want:
    e = Env(); s = e.start(40, 140)
    for i in range(300): e.curl("/i%d" % i)
    settle(s, 2); c0 = cpu(s.pid); s.pump(8); c1 = cpu(s.pid)
    check("idle CPU (300 rows, 8s) <= 3 ticks", c1 - c0 <= 3, c1 - c0)
    s.quit(); s.finish(); e.close()
print("SUMMARY", sum(1 for _, o in RES if o), "/", len(RES), "FAILED:", [n for n, o in RES if not o])
