#!/usr/bin/env python3
"""M9b QA: push N GET requests with many params/cookies through the proxy (127.0.0.1:18800) to the echo origin 18801."""
import http.client, sys, threading

N = int(sys.argv[1])
T = 8


def w(k):
    c = http.client.HTTPConnection("127.0.0.1", 18800)
    for i in range(k, N, T):
        c.request("GET", "http://127.0.0.1:18801/p%d/x?id=%d&u=%d&q%d=v" % (i % 50, i, i % 97, i % 300),
                  headers={"Cookie": "sid=s%d; k%d=v" % (i, i % 40)})
        c.getresponse().read()


ts = [threading.Thread(target=w, args=(k,)) for k in range(T)]
[t.start() for t in ts]
[t.join() for t in ts]
