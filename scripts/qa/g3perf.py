"""G3 perf: seed N rows straight into the project's history store (hexe not running), then drive the Logger."""
import sys
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "g3lib.py")).read())
exec(open(HERE + "/g3common.py").read())
import sqlite3
N = int(sys.argv[1]) if len(sys.argv) > 1 else 100000
s = S(30, 110); curl(s, "/a"); s.pump(.5); s.kill(); time.sleep(.5)
db = sqlite3.connect(QA + "/data/projects/default/history.sqlite")
srcs = ["proxy", "recast", "ritual"]
sts = [200, 200, 200, 301, 404, 500, 204]
t0 = 1793575186000000
req = b"GET /item/%d?id=%d HTTP/1.1\r\nHost: shop%d.test\r\nUser-Agent: x\r\n\r\n"
resp = b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 2\r\n\r\nok"
base = db.execute("select max(id) from entries").fetchone()[0]
db.execute("begin")
for i in range(N):
    k = base + 1 + i
    host = "shop%d.test" % (i % 7)
    r = req % (i, i, i % 7)
    db.execute("insert into entries(id,source,exchange_id,started_us,completed_us,total_us,scheme,host,port,method,url,http_version,status,req_len,resp_len,mime,media_type,has_params,tls,outcome,req_truncated,resp_truncated,oversize) values(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
               (k, srcs[i % 3] if i % 10 else "proxy", k, t0 + i * 1000, t0 + i * 1000 + 500, 500, "http", host, 80, "GET" if i % 5 else "POST",
                "/item/%d?id=%d" % (i, i), "HTTP/1.1", sts[i % 7], len(r), len(resp), "text", "text/plain", 1, 0, "completed", 0, 0, 0))
    db.execute("insert into messages(id,request,response) values(?,?,?)", (k, r, resp))
    db.execute("insert into entries_fts(rowid,url,host,heads) values(?,?,?,?)", (k, "/item/%d?id=%d" % (i, i), host, (r + b"\n" + resp).decode()))
db.commit(); db.close()
print("seeded", N)
s = S(30, 110)
s.send(ALT("9"), 3.0)
print(title(s)); print("rss MB", s.rss())


def timed(label, fn, wait_for=None, limit=30):
    t = time.time(); fn()
    while time.time() - t < limit:
        s.pump(.1)
        if wait_for is None or wait_for(): break
    dt = time.time() - t
    print("%-28s %.1fs  %s" % (label, dt, re.sub(r"[━]+", "━", title(s))[:60]))
    return dt


timed("scroll End x1", lambda: s.send(b"\x1b[F", .01), lambda: True)
timed("PgUp x30", lambda: [s.send(b"\x1b[5~", .01) for _ in range(30)])
timed("down x100 (rapid)", lambda: [s.send(b"\x1b[B", 0) for _ in range(100)])
s.pump(1)
# responsiveness probe: palette opens?
def probe(label):
    t = time.time(); s.send(b"\x10", 0)
    while time.time() - t < 20:
        s.pump(.05)
        if "Command palette" in s.text(): break
    print("probe %-22s palette appeared in %.2fs" % (label, time.time() - t)); s.send(b"\x1b", .3)
probe("idle")
for f in ["shop3.test", "host:shop3.test", "status:404", "source:ritual", "item/5000", "zzzznomatch", "method:post status:5xx"]:
    s.send("/", .1); s.send(b"\x15", .05)
    t = time.time(); s.send(f + "\r", 0)
    while time.time() - t < 30:
        s.pump(.1)
        if " of " in title(s) and "Log" in title(s): break
    print("filter %-26s %.1fs %s" % (f, time.time() - t, re.sub(r"[━]+", "━", title(s))[:50]))
s.send("x", 1)
t = time.time(); s.send("p", .2); print("pause", title(s)[:40])
curl(s, "/dur1"); curl(s, "/dur2")
t = time.time(); s.send("p", 0)
while time.time() - t < 20:
    s.pump(.1)
    if "paused" not in title(s): break
print("resume %.1fs" % (time.time() - t), re.sub(r"[━]+", "━", title(s))[:60])
probe("after resume")
bx = s.find(r"clear…"); t = time.time()
s.click(bx[0][0] + 1, bx[0][1], t=.5); s.send("y", 0)
while time.time() - t < 30:
    s.pump(.1)
    if "Log cleared" in s.text(): break
print("clear %.1fs" % (time.time() - t)); probe("after clear")
t = time.time(); s.send(b"\x10", .3); s.send("Show cleared", .3); s.send("\r", 0)
while time.time() - t < 30:
    s.pump(.1)
    if re.search(r"Log · \d{4,}", title(s)): break
print("show all %.1fs" % (time.time() - t), re.sub(r"[━]+", "━", title(s))[:50]); probe("after show all")
# proxy history after
s.send(ALT("2"), 2.0); print(re.sub(r"[━]+", "━", title(s))[:60])
print("rss MB", s.rss(), "alive", s.alive())
done(s)
