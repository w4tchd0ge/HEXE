#!/usr/bin/env python3
"""B5 local origin: ws echo (PORT), wss echo (PORT+1), banner/redis/irc raw TCP (PORT+2..4).
Usage: b5_origin.py PORT CERT KEY. Echo: text/binary echoed; text 'CLOSE:<code>:<reason>' closes;
'BIG:<n>' sends n bytes; 'BURST:<n>' sends n tiny frames; 'FRAG' sends a fragmented msg."""
import asyncio, ssl, sys, websockets
port, cert, key = int(sys.argv[1]), sys.argv[2], sys.argv[3]

async def echo(ws):
    async for m in ws:
        if isinstance(m, str) and m.startswith("CLOSE:"):
            _, c, r = m.split(":", 2); await ws.close(int(c), r); return
        if isinstance(m, str) and m.startswith("BIG:"):
            await ws.send(b"A" * int(m[4:])); continue
        if isinstance(m, str) and m.startswith("BURST:"):
            for i in range(int(m[6:])): await ws.send("x")
            continue
        if isinstance(m, str) and m.startswith("FRAG"):
            await ws.send(["frag-", "mented-", "msg"]); continue
        if isinstance(m, str) and m == "TICK":
            async def tick():
                for i in range(40):
                    await asyncio.sleep(.5)
                    try: await ws.send("tick %d" % i)
                    except Exception: return
            asyncio.ensure_future(tick()); continue
        if isinstance(m, str) and m == "PING":
            await ws.ping(b"srvping"); continue
        await ws.send(m)

async def banner(r, w):
    w.write(b"SSH-2.0-QAServer_1.0\r\n"); await w.drain()
    try:
        d = await r.read(100); w.write(b"echo:" + d); await w.drain()
    except Exception: pass
    w.close()

async def redis(r, w):
    d = await r.readline()
    w.write(b"+OK\r\n" if d.upper().startswith(b"SET ") else b"-ERR\r\n"); await w.drain(); w.close()

async def irc(r, w):
    d = await r.readline()
    w.write(b":srv 001 x :Welcome " + d); await w.drain(); w.close()

async def main():
    ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER); ctx.load_cert_chain(cert, key)
    kw = dict(max_size=None, ping_interval=None)
    async with websockets.serve(echo, "127.0.0.1", port, **kw), \
        websockets.serve(echo, "127.0.0.1", port + 1, ssl=ctx, **kw), \
        await asyncio.start_server(banner, "127.0.0.1", port + 2), \
        await asyncio.start_server(redis, "127.0.0.1", port + 3), \
        await asyncio.start_server(irc, "127.0.0.1", port + 4):
        print("ready", flush=True); await asyncio.Future()
asyncio.run(main())
