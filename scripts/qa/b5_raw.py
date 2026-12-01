#!/usr/bin/env python3
"""B5 raw ws origin that does the handshake by hand and then sends crafted frames.
usage: b5_raw.py PORT. Paths: /reserved /bigctl /closelinger /sink (logs bytes received to stdout as hex)."""
import asyncio, sys, base64, hashlib, struct
GUID = b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11"
def frame(op, payload=b"", fin=True, rsv=0):
    b0 = (0x80 if fin else 0) | (rsv << 4) | op
    n = len(payload)
    h = bytes([b0, n]) if n < 126 else bytes([b0, 126]) + struct.pack(">H", n)
    return h + payload
async def handle(r, w):
    head = await r.readuntil(b"\r\n\r\n")
    lines = head.split(b"\r\n"); path = lines[0].split()[1].decode()
    key = [l.split(b":", 1)[1].strip() for l in lines if l.lower().startswith(b"sec-websocket-key")][0]
    acc = base64.b64encode(hashlib.sha1(key + GUID).digest())
    w.write(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: " + acc + b"\r\n\r\n")
    await w.drain()
    if path.endswith("/reserved"):
        w.write(frame(0x3, b"x") + frame(1, b"after-reserved")); await w.drain()
    elif path.endswith("/bigctl"):
        w.write(frame(9, b"P" * 200) + frame(1, b"after-bigctl")); await w.drain()
    elif path.endswith("/rsv"):
        w.write(frame(1, b"rsv1-no-ext", rsv=4) + frame(1, b"after-rsv")); await w.drain()
    elif path.endswith("/closelinger"):
        w.write(frame(8, struct.pack(">H", 1001) + b"going away")); await w.drain(); w.close(); return
    elif path.endswith("/closekeep"):
        w.write(frame(8, struct.pack(">H", 1000))); await w.drain(); await asyncio.sleep(600); return
    elif path.endswith("/fin"):
        w.close(); return
    elif path.endswith("/silent"):
        await asyncio.sleep(600); return
    elif path.endswith("/truncclose"):
        w.write(b"\x81\x7e\x10\x00abc"); await w.drain(); await asyncio.sleep(1); w.close(); return
    try:
        while True:
            d = await r.read(4096)
            if not d: break
            print(path, "origin got", d.hex(), flush=True)
            w.write(frame(1, b"ack"))
            await w.drain()
    except Exception: pass
    w.close()
async def main():
    srv = await asyncio.start_server(handle, "127.0.0.1", int(sys.argv[1]))
    print("ready", flush=True)
    async with srv: await srv.serve_forever()
asyncio.run(main())
