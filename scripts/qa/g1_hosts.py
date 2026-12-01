#!/usr/bin/env python3
"""Fire N requests at N distinct loopback hosts (127.x.y.z:9, refused) through the proxy. usage: g1_hosts.py N [proxy_port]"""
import socket, sys, threading
n = int(sys.argv[1]); port = int(sys.argv[2]) if len(sys.argv) > 2 else 18080
def work(lo, hi):
    for i in range(lo, hi):
        host = "127.%d.%d.%d" % (10 + (i >> 16), (i >> 8) & 255, i & 255)
        try:
            s = socket.create_connection(("127.0.0.1", port), timeout=5)
            s.sendall(("GET http://%s:9/p/%d?x=1 HTTP/1.1\r\nHost: %s:9\r\nConnection: close\r\n\r\n" % (host, i, host)).encode())
            s.recv(4096); s.close()
        except Exception as e:
            pass
ts = [threading.Thread(target=work, args=(k * n // 16, (k + 1) * n // 16)) for k in range(16)]
[t.start() for t in ts]; [t.join() for t in ts]
