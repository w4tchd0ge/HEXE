#!/usr/bin/env python3
"""B5 smoke: start origin + hexe, traffic via proxy (ws + wss), show WebSockets history."""
import sys, subprocess, asyncio, ssl, os, time
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "b5lib.py")).read())
import websockets
from websockets.asyncio.client import connect
OP = freeport()
while freeport() == OP or True:
    break
org = subprocess.Popen([sys.executable, HERE + "/b5_origin.py", str(OP), QA + "/o.crt", QA + "/o.key"], stdout=subprocess.PIPE)
org.stdout.readline()
s = S(24, 80)
s.show("start")
cas = subprocess.run(["find", QA + "/data", "-name", "*.pem", "-o", "-name", "*.crt"], capture_output=True, text=True).stdout
print(cas)
async def run():
    async with connect("ws://127.0.0.1:%d/chat" % OP, proxy="http://127.0.0.1:%d" % s.port) as w:
        await w.send("hello"); print(await w.recv())
        await w.send(b"\x00\x01\xff"); print(await w.recv())
        await w.ping(b"pp"); await w.pong(b"u")
        await w.send("CLOSE:1008:bye")
        try: await w.recv()
        except Exception as e: print("closed", e)
try: asyncio.run(run())
except Exception as e: print("ERR", repr(e))
s.send(ALT("W"), .8)
s.show("ws view")
s.kill(); org.kill()
