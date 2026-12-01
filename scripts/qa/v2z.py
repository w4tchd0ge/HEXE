import sys, os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v2lib.py")).read())
fresh()
op, log = vorigin()
s = mk(40, 120)
def raw(path, extra=b""):
    k = socket.create_connection(("127.0.0.1", s.port));
    k.sendall(b"GET http://127.0.0.1:%d%s HTTP/1.1\r\nHost: 127.0.0.1:%d\r\n%s\r\n" % (op, path, op, extra))
    k.settimeout(5)
    try:
        while k.recv(65536): pass
    except Exception: pass
    k.close(); s.pump(.4)
raw(b"/esc\x1b]0;PWNED-T\x07\xe2\x80\xaeRTL\x01\x7f?q=1")       # hostile path
raw(b"/esc" + b"A" * 60000)                                         # huge path
raw(b"/esc%00%1b[2J", b"X-Evil: a\x1b]0;REQHDR\x07b\r\n")
s.send(b"\x1bp", .5)
sh(s, "history", (3, 10))
print("ctl count before:", s.sc.ctl)
s.click(30, 6); s.pump(.8); os.write(s.fd, ALT_F); s.pump(.8); print(status(s))
print(status(s))
go_findings(s); s.pump(.5)
sh(s, "findings", (2, 14))
print("raw OSC leaked to host terminal:", b"PWNED" in s.raw.replace(b"PWNED-TITLE", b"").replace(b"PWNED-T\x07", b""), "ctl:", s.sc.ctl, "osc:", repr(getattr(s.sc, "osc", None))[:80])
# look at titles
s.send(b"\t", .3); s.send(b"\x1b[F", .4); s.send(b"\r", .6)
sh(s, "evidence", (2, 14))
s.send(b"\x1b[1;3C", .8); sh(s, "evidence resp", (20, 40))
print("alive", s.alive(), "ctl", s.sc.ctl)
for m in re.findall(rb"\x1b\][^\x07\x1b]*[\x07\x1b]", s.raw): print("OSC seen:", m[:80])
s.kill()
