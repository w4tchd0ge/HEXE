#!/usr/bin/env python3
"""B5 ws client scenarios. usage: b5cli.py SCENARIO PROXYPORT URL [cafile]"""
import sys, asyncio, ssl
from websockets.asyncio.client import connect
sc, pp, url = sys.argv[1], sys.argv[2], sys.argv[3]
ctx = None
if url.startswith("wss"):
    ctx = ssl.create_default_context(cafile=sys.argv[4])
async def main():
    kw = dict(proxy="http://127.0.0.1:" + pp, ssl=ctx, max_size=None, ping_interval=None, close_timeout=2)
    if sc == "nodeflate" or __import__("os").environ.get("NODEFLATE"): kw["compression"] = None
    async with connect(url, **kw) as w:
        if sc in ("basic", "nodeflate"):
            await w.send("hello"); print(await w.recv())
            await w.send(b"\x00\x01\xff\xfebin"); print(await w.recv())
            await w.send("FRAG"); print(await w.recv())
            pw = await w.ping(b"cli"); await pw
            await w.send("PING"); await asyncio.sleep(.3)
            await w.send("CLOSE:1008:bye")
            try: await w.recv()
            except Exception as e: print("closed", e)
        elif sc == "fragc":   # client-side fragmented
            await w.send(["a-", "b-", "c"]); print(await w.recv())
            await w.send("hold"); print(await w.recv())
        elif sc == "interactive":   # send N msgs with gaps; print replies
            for i in range(int(sys.argv[-1])):
                await w.send("m%d" % i)
                try: print(await asyncio.wait_for(w.recv(), 20), flush=True)
                except Exception as e: print("no reply", repr(e), flush=True)
        elif sc == "tick":   # args: msgs to send with 1.5s gaps, then linger
            import time
            t0 = time.time()
            async def rd():
                try:
                    async for m in w: print("%.1f recv %r" % (time.time() - t0, m if len(m) < 60 else len(m)), flush=True)
                except Exception as e: print("%.1f reader end %r" % (time.time() - t0, e), flush=True)
            r = asyncio.ensure_future(rd())
            for m in sys.argv[5:]:
                await asyncio.sleep(1.5); print("%.1f send %s" % (time.time() - t0, m), flush=True); await w.send(m)
            await asyncio.sleep(float(__import__("os").environ.get("LINGER", "12"))); print("done", flush=True)
        elif sc == "big":
            await w.send("BIG:21000000"); m = await w.recv(); print("got", len(m))
            await w.send("after"); print(await w.recv())
        elif sc == "bigc":
            await w.send(b"B" * 20_000_000); m = await w.recv(); print("got", len(m))
            await w.send("after"); print(await w.recv())
        elif sc == "burst":
            await w.send("BURST:100000"); n = 0
            while n < 100000:
                await w.recv(); n += 1
            print("received", n)
        elif sc == "closecode":
            await w.close(int(sys.argv[-2]) if False else 1000, "")
        elif sc == "hold":
            await asyncio.sleep(3600)
asyncio.run(main())
