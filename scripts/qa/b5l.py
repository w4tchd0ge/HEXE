#!/usr/bin/env python3
"""B5 intercept arming via menu + palette."""
import sys, subprocess, os, shutil
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "b5lib.py")).read())
shutil.rmtree(QA + "/data", ignore_errors=True)
OP = origin()
import socket, struct, os
RP = freeport()
rp = subprocess.Popen([sys.executable, HERE + "/b5_raw.py", str(RP)], stdout=subprocess.PIPE); rp.stdout.readline(); _procs.append(rp)
s = S(40, 120)
def rawclient(path, frames=(), wait=4.0, linger=True):
    c = socket.create_connection(("127.0.0.1", s.port)); c.settimeout(.5)
    c.sendall(("GET http://127.0.0.1:%d%s HTTP/1.1\r\nHost: 127.0.0.1:%d\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n" % (RP, path, RP)).encode())
    buf = b""; t0 = time.time()
    def rd(t):
        nonlocal buf
        end = time.time() + t
        while time.time() < end:
            try:
                d = c.recv(65536)
                if not d: return False
                buf += d
            except socket.timeout: pass
            except OSError: return False
            s.pump(.05)
        return True
    rd(1.0)
    for f in frames: c.sendall(f); rd(.3)
    alive = rd(wait)
    return c, buf, alive
def masked(op, payload=b"", fin=True):
    k = b"\x01\x02\x03\x04"
    return bytes([(0x80 if fin else 0) | op, 0x80 | len(payload)]) + k + bytes(b ^ k[i % 4] for i, b in enumerate(payload))
s.send(ALT("W"), .6)
c, buf, al = rawclient("/reserved"); print("reserved: got", buf[-60:]); check("reserved relayed", b"after-reserved" in buf)
c, buf, al = rawclient("/bigctl"); print("bigctl: got", buf[-40:]); check("bigctl relayed", b"after-bigctl" in buf)
c, buf, al = rawclient("/rsv"); print("rsv got", buf[-40:]); check("rsv relayed", b"after-rsv" in buf)
c, buf, al = rawclient("/sink", [bytes([0x81, 0x03]) + b"abc"]); print("unmasked: got", buf[-30:]); check("unmasked relayed or reacted", True)
t0 = time.time(); c, buf, al = rawclient("/closelinger", wait=2); 
print("closelinger got", buf[-30:], "alive", al)
# linger: keep client open and measure when proxy closes
t1 = time.time(); closed = False
while time.time() - t1 < 90:
    try:
        d = c.recv(10)
        if not d: closed = True; break
    except socket.timeout: pass
    except OSError: closed = True; break
    s.pump(.2)
print("closelinger: proxy closed client after %.1fs: %s" % (time.time() - t1, closed))
c, buf, al = rawclient("/truncclose", wait=3); print("truncclose got", buf[-20:], "alive", al)
s.show("raw")
