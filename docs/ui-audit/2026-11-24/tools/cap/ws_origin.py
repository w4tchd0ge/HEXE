#!/usr/bin/env python3
"""Loopback-only WebSocket echo origin + client for the capture scripts.
  ws_origin.py serve PORT              echo server on 127.0.0.1 (greets with 2 frames)
  ws_origin.py client PROXY_PORT PORT  opens a WS to the origin THROUGH the proxy, sends a few messages
"""
import base64, hashlib, os, socket, struct, sys, threading, time
GUID = b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11"

def frame(op, data, mask=False):
    h = bytes([0x80 | op])
    n = len(data)
    mb = 0x80 if mask else 0
    if n < 126: h += bytes([mb | n])
    elif n < 65536: h += bytes([mb | 126]) + struct.pack(">H", n)
    else: h += bytes([mb | 127]) + struct.pack(">Q", n)
    if mask:
        k = os.urandom(4)
        return h + k + bytes(b ^ k[i % 4] for i, b in enumerate(data))
    return h + data

def read_frame(s):
    def rd(n):
        b = b""
        while len(b) < n:
            c = s.recv(n - len(b))
            if not c: raise EOFError
            b += c
        return b
    h = rd(2); op = h[0] & 15; n = h[1] & 127; m = h[1] & 128
    if n == 126: n = struct.unpack(">H", rd(2))[0]
    elif n == 127: n = struct.unpack(">Q", rd(8))[0]
    k = rd(4) if m else b""
    d = rd(n)
    if m: d = bytes(b ^ k[i % 4] for i, b in enumerate(d))
    return op, d

def handle(c):
    try:
        req = b""
        while b"\r\n\r\n" not in req: req += c.recv(4096)
        key = [l.split(b":", 1)[1].strip() for l in req.split(b"\r\n") if l.lower().startswith(b"sec-websocket-key")][0]
        acc = base64.b64encode(hashlib.sha1(key + GUID).digest())
        c.sendall(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: " + acc + b"\r\n\r\n")
        c.sendall(frame(1, b'{"hello":"server","seq":1}'))
        c.sendall(frame(2, bytes(range(32))))
        while True:
            op, d = read_frame(c)
            if op == 8: c.sendall(frame(8, b"")); break
            c.sendall(frame(op, b"echo: " + d))
    except Exception:
        pass
    finally:
        c.close()

if sys.argv[1] == "serve":
    s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    s.bind(("127.0.0.1", int(sys.argv[2]))); s.listen(8)
    while True:
        c, _ = s.accept(); threading.Thread(target=handle, args=(c,), daemon=True).start()
else:
    pp, op_ = int(sys.argv[2]), int(sys.argv[3])
    s = socket.create_connection(("127.0.0.1", pp), timeout=8)
    key = base64.b64encode(os.urandom(16)).decode()
    s.sendall(f"GET http://127.0.0.1:{op_}/ws HTTP/1.1\r\nHost: 127.0.0.1:{op_}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n".encode())
    r = b""
    while b"\r\n\r\n" not in r: r += s.recv(4096)
    print(r.split(b"\r\n")[0].decode())
    for m in (b'{"action":"subscribe","channel":"orders"}', b"ping from client", "wide 漢字 \x1b[31mred".encode()):
        s.sendall(frame(1, m, mask=True)); time.sleep(0.2)
        try: read_frame(s)
        except Exception: pass
    s.sendall(frame(8, b"", mask=True)); time.sleep(0.3)
