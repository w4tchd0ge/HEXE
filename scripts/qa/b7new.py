#!/usr/bin/env python3
"""B7 re-test of the reworked history (selection/follow, [history] keys, filter field, chips, load).
usage: HEXE_BIN=... b7new.py [sel keys filt chips sizes load]"""
import sys as _s, os as _o
_a = _s.argv; exec(open(_o.path.join(_o.path.dirname(_o.path.abspath(_a[0])), "b7lib.py")).read()); sys.argv = _a
want = set(sys.argv[1:]) or {"sel", "keys", "filt", "chips", "sizes", "load"}
def rows(s):
    out = []
    for i, l in enumerate(lines(s)):
        m = re.match(r"^┃\s+[▸*\s]*(\d+)\s", l)
        if m: out.append((i + 1, int(m.group(1)), l))
    return out
def status(s): return lines(s)[-1]
def sel(s):
    """path shown in the Request pane (selection), or None"""
    m = re.search(r"GET (/\S+) HTTP", screen(s)); return m.group(1) if m else None
def selrow(s):
    for _, n, l in rows(s):
        if "▸" in l.split(str(n))[0]: return n
def titleline(s): return lines(s)[2]
def pal(s, q): s.send(b"\x10", .3); s.send(q.encode(), .3); s.send(b"\r", .6)
DEL = b"\x1b[3~"
def mk(n=0, **k):
    e = Env(**k); s = e.start()
    for i in range(n): e.curl("/p%d" % i)
    s.pump(1.2); return e, s
def end(e, s): s.quit(); s.finish(); e.close()

if "sel" in want:
    e, s = mk(3)
    check("fresh: nothing selected", sel(s) is None and selrow(s) is None)
    s.send(b"\x1b[A", .4); check("first Up selects LAST row", selrow(s) == 3, (selrow(s), sel(s)))
    end(e, s)
    e, s = mk(3)
    s.send(b"j", .4); check("first j selects FIRST row", selrow(s) == 1, selrow(s))
    end(e, s)
    e, s = mk(3)
    s.send(b"k", .4); check("first k selects LAST row", selrow(s) == 3, selrow(s))
    end(e, s)
    e, s = mk(3)
    s.send(b"\x1b[B", .4); check("first Down selects FIRST row", selrow(s) == 1, selrow(s))
    # selection stays with new traffic
    s.send(b"G", .4); check("G selects newest", selrow(s) == 3 and sel(s) == "/p2", (selrow(s), sel(s)))
    for i in range(4): e.curl("/n%d" % i)
    s.pump(1)
    check("new rows never move selection (on newest)", sel(s) == "/p2" and selrow(s) == 3, (selrow(s), sel(s)))
    s.send(b"g", .4); check("g selects first", selrow(s) == 1, selrow(s))
    # mouse: click row 2 then add traffic
    rr = rows(s); y = [l for l, n, _ in rr if n == 2][0]
    s.send(clk(30, y), .4); check("click selects row 2", selrow(s) == 2, selrow(s))
    for i in range(30): e.curl("/m%d" % i)
    s.pump(1.5)
    check("click-selection kept amid 30 new rows", sel(s) == "/p1", (selrow(s), sel(s)))
    check("badge 'N new' shown once row scrolled away", re.search(r"\d+ new", screen(s)) is not None, status(s))
    m = re.search(r"(\d+) new", screen(s))
    if m:
        ly = [i + 1 for i, l in enumerate(lines(s)) if re.search(r"\d+ new", l)][0]
        lx = lines(s)[ly - 1].index(m.group(0)) + 2
        s.send(clk(lx, ly), .6); check("badge click selects newest", selrow(s) == 37, (selrow(s), sel(s)))
    end(e, s)

if "keys" in want:
    e, s = mk(4)
    s.send(b"j", .3)
    s.send(b"h", .5); t = screen(s); check("h highlights (toast/mark)", re.search(r"ighlight", t) is not None, status(s))
    s.send(b"H", .5); check("H prev colour toast", re.search(r"ighlight|colou?r", screen(s)) is not None, status(s))
    s.send(b"c", .5); check("c opens comment field", "omment" in screen(s), status(s))
    s.send(b"hello", .3); s.send(b"\r", .5)
    check("comment saved on Enter (row shows)", "hello" in screen(s), screen(s)[:900])
    s.send(b"c", .4); s.send(b"zzz", .3); s.send(b"\x1b", .5)
    check("Esc discards comment edit", "zzz" not in screen(s) and "hello" in screen(s))
    # sort
    s.send(b"s", .5); h1 = lines(s)[4]; s.send(b"s", .5); h2 = lines(s)[4]
    check("s cycles sort column", h1 != h2 and ("▲" in h2 or "▼" in h2), (h1, h2))
    s.send(b"S", .5); h3 = lines(s)[4]; check("S reverses", h3 != h2, (h2, h3))
    pal(s, "sort"); s.send(b"\x1b", .3)
    # restore sort by clicking '#' header
    # delete flows
    n0 = count = len(rows(s))
    s.send(DEL, .5); check("Del asks", re.search(r"Delete history", status(s)) is not None, status(s)); print(rows(s) and len(rows(s)), n0)
    s.send(b"\x1b", .5); check("Esc cancels delete", len(rows(s)) == n0)
    s.send(DEL, .4); s.send(b"\r", .5); check("Enter defaults to Cancel", len(rows(s)) == n0, (len(rows(s)), screen(s)[-600:]))
    s.send(DEL, .4); s.send(DEL, .6); check("Del+Del deletes", len(rows(s)) == n0 - 1, len(rows(s)))
    s.send(DEL, .4)
    if not rows(s) or selrow(s) is None: s.send(b"j", .3); s.send(DEL, .4)
    s.send(b"y", .6); check("Del+y deletes", len(rows(s)) == n0 - 2, len(rows(s)))
    s.send(b"x", .4); check("x with no filters is harmless", s.alive())
    # QA-14: toast keeps listener/count/pending
    st = status(s); check("QA-14 status bar keeps 'in history' during delete toast", "in history" in st, st)
    end(e, s)
    # QA-14 with intercept pending + toast
    e, s = mk(2, intercept=True)
    p = e.curl("/hold", bg=True); s.pump(1.2)
    s.send(b"j", .3); s.send(DEL, .3); s.send(DEL, .8)
    st = status(s); check("QA-14 toast keeps 'N pending'", "pending" in st, st)
    s.send(b"\x14", .4); p.kill()
    end(e, s)

if "filt" in want:
    e, s = mk(5)
    s.send(b"/", .4); t = screen(s)
    check("empty field shows placeholder", "url, host or header text" in t, lines(s)[3])
    check("field hint Enter apply / Esc cancel", "Esc cancel" in screen(s) and "Enter apply" in screen(s), status(s))
    s.send(b"p3", .9); check("typing filters live", len(rows(s)) == 1, len(rows(s)))
    s.send(b"\x1b", .6); check("Esc restores (all rows back)", len(rows(s)) == 5, len(rows(s)))
    s.send(b"/", .3); s.send(b"p3", .9); s.send(b"\r", .6)
    check("Enter keeps filter", len(rows(s)) == 1, len(rows(s)))
    check("clear chip visible", "clear" in lines(s)[3], lines(s)[3])
    s.send(b"/", .3); s.send(b"2", .9); s.send(b"\x1b", .6)
    check("Esc restores to previous text (p3), not empty", len(rows(s)) == 1, len(rows(s)))
    # blur by click on a row
    s.send(b"x", .6); check("x clears filters", len(rows(s)) == 5, len(rows(s)))
    s.send(b"/", .3); s.send(b"p1", .9)
    y = lines(s).index([l for l in lines(s) if l.startswith("┃") and "p1" in l][0]) + 1
    s.send(clk(40, y), .6)
    check("blur (click row) keeps filter", len(rows(s)) == 1, (len(rows(s)), titleline(s)))
    s.send(b"/", .3); s.send(b"\x15", .4); s.send(b"\r", .6); check("Ctrl+U clears in field, Enter", len(rows(s)) == 5, len(rows(s)))
    end(e, s)

if "chips" in want:
    e, s = mk(0)
    e.curl("/a"); e.curl("/s.js"); e.curl("/s.css"); e.curl("/404"); s.pump(1.2)
    def chip(name):
        l = lines(s)[3]; i = l.index(name); return i + 2
    n0 = len(rows(s))
    s.send(clk(chip("hide:static"), 4), .8)
    check("hide:static hides js/css rows", len(rows(s)) < n0, (n0, len(rows(s)), lines(s)[3]))
    check("clear chip appears", "clear" in lines(s)[3], lines(s)[3])
    s.send(clk(chip("clear"), 4), .8)
    check("clear chip restores", len(rows(s)) == n0 and "clear" not in lines(s)[3].split("params")[-1].replace("clear","",0) or len(rows(s)) == n0, (len(rows(s)), lines(s)[3]))
    check("clear chip disappears", not re.search(r"\bclear\b", lines(s)[3]), lines(s)[3])
    s.send(clk(chip("4xx"), 4), .6); check("4xx chip filters", len(rows(s)) == 1, len(rows(s)))
    s.send(b"x", .5); check("x restores", len(rows(s)) == n0)
    end(e, s)

if "sizes" in want:
    e, s = mk(0)
    e.curl("/big"); e.curl("/hello"); s.pump(1.5)
    s.send(b"G", .6)
    s.send(clk(30, [l for l, n, t in rows(s) if "/big" in t][0]), .8)
    t = "\n".join(lines(s)[-20:]); print([l for l in lines(s) if "Response" in l][-1])
    check("big resp title MiB, no 'K B'", "MiB" in t and "K B" not in t, [l for l in lines(s) if "Response" in l])
    check("UTC column header", "UTC" in lines(s)[4], lines(s)[4])
    check("pane border editor status Ln/Col", "Ln 1, Col 1" in screen(s))
    end(e, s)

if "load" in want:
    e, s = mk(5)
    # sort by status (palette 's' cycles; click header instead)
    l = lines(s)[4]; s.send(clk(l.index("Status") + 2, 5), .5)
    check("sorted by status", re.search(r"Status\s*[▲▼]", lines(s)[4]) is not None, lines(s)[4])
    s.send(b"j", .3); k0 = sel(s)
    stop = threading.Event(); sent = [0]
    def worker():
        import http.client
        per = 32 / 200.0
        while not stop.is_set():
            t1 = time.time()
            try:
                c = http.client.HTTPConnection("127.0.0.1", e.port, timeout=5)
                c.request("GET", "http://127.0.0.1:%d/l%d" % (e.oport, sent[0]), headers={"Connection": "close"}); c.getresponse().read(); c.close(); sent[0] += 1
            except Exception: pass
            time.sleep(max(0, per - (time.time() - t1)))
    ws = [threading.Thread(target=worker) for _ in range(32)]
    class _T:
        def start(self): [w.start() for w in ws]
        def join(self): [w.join() for w in ws]
    th = _T(); th.start()
    t0 = time.time(); lat = []; cp0 = cpu(s.pid)
    while time.time() - t0 < 30:
        a = time.time(); os.write(s.fd, b"\x10"); 
        while "Command palette" not in s.scr.text() and time.time() - a < 5: s.pump(.02)
        lat.append(time.time() - a); s.send(b"\x1b", .1)
        time.sleep(.5)
    stop.set(); th.join()
    s.pump(1); check("load: selection kept (same row id)", sel(s) == k0, (k0, sel(s)))
    check("load: ~%d requests in 30s (%.0f/s)" % (sent[0], sent[0] / 30), sent[0] > 4500, sent[0])
    s.pump(1)
    check("load: UI responsive (max key latency %.2fs)" % max(lat), max(lat) < 1.0, max(lat))
    check("load: process alive", s.alive())
    print("count line:", status(s))
    s.pump(3); a = cpu(s.pid); s.pump(5); b = cpu(s.pid)
    check("CPU settles after traffic (%d ticks / 5s)" % (b - a), b - a <= 5, b - a)
    end(e, s)
print("done", sum(1 for _, ok in RES if ok), "/", len(RES))
