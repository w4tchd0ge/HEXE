import sys, asyncio
from websockets.asyncio.client import connect
pp, url, n, m = sys.argv[1], sys.argv[2], int(sys.argv[3]), int(sys.argv[4])
async def one(i):
    try:
        async with connect(url, proxy="http://127.0.0.1:" + pp, open_timeout=60, close_timeout=5) as w:
            for k in range(m):
                await w.send("c%d-%d" % (i, k)); r = await w.recv()
                if r != "c%d-%d" % (i, k): return "bad"
        return "ok"
    except Exception as e: return repr(e)[:60]
async def main():
    r = await asyncio.gather(*(one(i) for i in range(n)))
    from collections import Counter; print(Counter(r))
asyncio.run(main())
