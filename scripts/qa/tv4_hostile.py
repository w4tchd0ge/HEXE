"""Send requests with hostile Host headers through the hexe proxy (loopback only).
usage: tv4_hostile.py PROXYPORT TARGETPORT"""
import socket, sys

pp, tp = int(sys.argv[1]), int(sys.argv[2])
hosts = [
    b"esc\x1b[31mred\x1b[0m.test",
    b"osc\x1b]0;PWNED\x07title.test",
    b"bidi\xe2\x80\xaeevil\xe2\x80\xac.test",
    "zw​​idth.test".encode(),
    "nb    sp.test　　　99999".encode(),
    "pipe│bar.test".encode(),
    "dia◇mond.test".encode(),
    b"{app.quit}.test",
    b"{ca_path}",
    b"{config_dir}{recast.switch_to}",
    b"A" * 10000,
    b"inv\xff\xfe\xfdalid.test",
    b"ctl\x01\x02\x7f.test",
    "comb́́́ine.test".encode(),
    "wideＡＢＣ.test".encode(),
]
for h in hosts:
    s = socket.create_connection(("127.0.0.1", pp), timeout=5)
    req = b"GET http://127.0.0.1:%d/hostile HTTP/1.1\r\nHost: " % tp + h + b"\r\nConnection: close\r\n\r\n"
    s.sendall(req)
    try:
        s.recv(4096)
    except Exception:
        pass
    s.close()
print("sent", len(hosts))
