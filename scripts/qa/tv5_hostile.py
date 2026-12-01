"""tv5_hostile.py PROXYPORT TARGETPORT : send requests with hostile Host headers through the proxy (loopback)"""
import socket, sys, time
pp, tp = int(sys.argv[1]), int(sys.argv[2])
hosts = [b"a\xe2\x94\x82b.test", b"x\xe2\x97\x87hexe.demo: pwned \xe2\x97\x87.test", b"nb\xc2\xa0\xc2\xa0\xc2\xa0\xc2\xa0\xc2\xa0\xc2\xa0\xc2\xa0\xc2\xa0spoof.test",
         b"esc\x1b[31mred\x1b]0;title\x07.test", b"bidi\xe2\x80\xaeevil.test", b"{ca_path}.test", b"{host}{port}.test", b"%s%n.test", b"zw\xe2\x80\x8b\xe2\x80\x8bz.test", b"long" + b"A" * 300 + b".test"]
for h in hosts:
    s = socket.create_connection(("127.0.0.1", pp))
    s.sendall(b"GET http://127.0.0.1:%d/h HTTP/1.1\r\nHost: " % tp + h + b"\r\nConnection: close\r\n\r\n")
    s.settimeout(3)
    try:
        while s.recv(4096): pass
    except Exception: pass
    s.close()
print("sent", len(hosts))
