"""E6: Oracle HTTP detail drag selection (mock interactsh from k5)."""
import os, sys
_d = os.path.dirname(os.path.abspath(__file__))
exec(open(os.path.join(_d, "r3lib.py")).read())
_a = sys.argv; exec(open(os.path.join(_d, "k5lib.py")).read()); sys.argv = _a
class _Shim:
    def __init__(s, sess): s.s = sess
    def lines(s):
        L = s.s.scr.text().split("\n"); return (L + [""] * s.s.r)[:s.s.r]
    @property
    def rows(s): return s.s.r
def wait_for(s, text, t=6):
    end = time.time() + t
    while time.time() < end:
        if text in screen(s): return True
        s.pump(.2)
    return text in screen(s)
def hit(k, pid, raw, resp, kind="http"):
    it = {"protocol": kind, "remote-address": "192.0.2.5", "timestamp": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()), "raw-request": raw, "raw-response": resp}
    ctl(k.mport, "/_hit", {"id": pid, "interaction": it, "full": pid})
k = K(); s = k.start(40, 140); wait_for(s, "Turn on Oracle?", 4); s.pump(1.3)
p = s.scr.find("[ Turn on ]")
if p: s.send(clk(p[0] + 3, p[1]), 1.5)
s.pump(1.2); s.send(ALT_SC, .8)
s.sc = _Shim(s)
s.send(ALT_C, 1.2); s.pump(1.0)
m = payload_of(s); pid = m.group(1) if m else None; print("payload id", pid)
body = "".join("line%02d alpha=beta; token_%d cookie=abc123xyz\r\n" % (i, i) for i in range(1, 30))
req = "GET /qa?x=1 HTTP/1.1\r\nHost: %s\r\nUser-Agent: qa\r\nCookie: sid=abc123\r\n\r\n%s" % (pid, body)
resp = "HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\n" + body
if pid: hit(k, pid, req, resp)
s.pump(4); print("\n".join(l[:140] for l in s.sc.lines()))
print("\n".join(l[:140] for l in s.sc.lines()[:8]))
s.click = lambda x, y, b=0, t=.3: s.send(press(x, y, b) + release(x, y, b), t)
s.dbl = lambda x, y, t=.4: (s.send(press(x, y) + release(x, y) + press(x, y) + release(x, y), t))
s.click(30, 7, t=1.0)
print("\n".join(l[:140] for l in s.sc.lines()))
m = find_marker(s, "line01"); print("marker", m)
if m: e6(s, "oracle detail request", m[0] + 5, m[1], m[0] + 18, m[1] + 2, m[0], 68)
m = find_marker(s, "line01", nth=1); print("marker2", m)
if m: e6(s, "oracle detail response", m[0] + 5, m[1], m[0] + 18, m[1] + 2, m[0], 138)
k.close()
