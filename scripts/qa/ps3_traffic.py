#!/usr/bin/env python3
# Synthetic data only, generated from fixed seeds; talks to 127.0.0.1 only.
"""PS3 QA: send N rounds of mixed traffic to the loopback target through the
hexe proxy. Usage: ps3_traffic.py PROXY_PORT TARGET_PORT [ROUNDS] [CANARY]"""
import sys, urllib.request

proxy, target = int(sys.argv[1]), int(sys.argv[2])
rounds = int(sys.argv[3]) if len(sys.argv) > 3 else 30
canary = sys.argv[4] if len(sys.argv) > 4 else ""
op = urllib.request.build_opener(urllib.request.ProxyHandler({"http": "http://127.0.0.1:%d" % proxy}))
base = "http://127.0.0.1:%d" % target
n = 0


def go(path, data=None, hdr=None):
    global n
    rq = urllib.request.Request(base + path, data=data, headers=hdr or {})
    try:
        op.open(rq, timeout=10).read()
    except Exception as e:  # 404 etc. are fine
        getattr(e, "read", lambda: b"")()
    n += 1


for r in range(rounds):
    go("/", hdr={"Cookie": "session=SessCookieVal123"})
    for i in range(4):
        go("/page/%d" % ((r * 4 + i) % 60))
    go("/api/item/%d" % r, hdr={"Accept": "application/json"})
    go("/api/item/%d" % (r + 100))
    if r % 5 == 0:
        go("/bin.gz", hdr={"Accept-Encoding": "gzip"})
        go("/img.png")
        go("/login", data=b"user=alice&pass=hunter%d" % r, hdr={"Content-Type": "application/x-www-form-urlencoded"})
    if canary and r % 10 == 0:
        go("/reflect?q=" + canary)
go("/page/7")
go("/page/9")
go("/nothere")
print("sent", n)
