#!/usr/bin/env python3
# Synthetic data only, generated from fixed seeds; talks to 127.0.0.1 only.
"""PS3 QA: fill a project with large responses through the hexe proxy, in
parallel. Usage: ps3_big.py PROXY_PORT TARGET_PORT COUNT KB"""
import sys, urllib.request
from concurrent.futures import ThreadPoolExecutor

proxy, target, count, kb = (int(a) for a in sys.argv[1:5])
op = urllib.request.build_opener(urllib.request.ProxyHandler({"http": "http://127.0.0.1:%d" % proxy}))


def one(n):
    try:
        return len(op.open("http://127.0.0.1:%d/big/%d?kb=%d" % (target, n, kb), timeout=60).read())
    except Exception as e:
        return -1


with ThreadPoolExecutor(8) as ex:
    sizes = list(ex.map(one, range(count)))
print("sent", count, "failed", sum(1 for s in sizes if s < 0), "bytes", sum(s for s in sizes if s > 0))
