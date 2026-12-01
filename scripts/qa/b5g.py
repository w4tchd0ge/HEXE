#!/usr/bin/env python3
"""B5 intercept arming via menu + palette."""
import sys, subprocess, os, shutil
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "b5lib.py")).read())
shutil.rmtree(QA + "/data", ignore_errors=True)
OP = origin()
import socket
s = S(40, 120)
def connect(port):
    c = socket.create_connection(("127.0.0.1", s.port)); c.settimeout(5)
    c.sendall(b"CONNECT 127.0.0.1:%d HTTP/1.1\r\nHost: 127.0.0.1:%d\r\n\r\n" % (port, port))
    buf = b""
    while b"\r\n\r\n" not in buf: buf += c.recv(4096)
    return c, buf
def rt(name, port, send, expect):
    try:
        c, hdr = connect(port)
        print(name, "CONNECT reply:", hdr.split(b"\r\n")[0])
        data = b""
        if send:
            c.sendall(send)
        end = time.time() + 4
        while expect not in data and time.time() < end:
            try: d = c.recv(4096)
            except socket.timeout: break
            if not d: break
            data += d
        check(name, expect in data, data)
    except Exception as e: check(name, False, repr(e))
for armed in (False, True):
    if armed:
        s.send(ALT("W"), .5)
        for w in ("server", "client"): s.send("\x10", .4); s.send("WebSocket messages to the " + w, .4); s.send("\r", .4)
        s.send("\x14", .4)
    p = origin_ports = OP
    rt("ssh banner (armed=%s)" % armed, OP + 2, b"", b"SSH-2.0-QAServer_1.0\r\n")
    rt("ssh banner reply", OP + 2, b"SSH-2.0-client\r\n", b"echo:SSH-2.0-client")
    rt("redis SET", OP + 3, b"SET k v\r\n", b"+OK")
    rt("irc NICK", OP + 4, b"NICK x\r\n", b"Welcome NICK x")
    s.pump(.5)
s.send(ALT("I"), .5); s.show("intercept view after tunnels")
s.send(ALT("H"), .5); s.show("http history")
