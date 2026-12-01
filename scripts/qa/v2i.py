import sys, os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v2lib.py")).read())
fresh()
op, log = vorigin()
s = mk(40, 120)
s.send(b"\x1bR", .5); s.send(b"\x0e", .5)
s.paste("curl -L http://127.0.0.1:%d/redir" % op, .8)
sh(s, "pasted", (1, 12)); print(status(s))
s.send(b"\x1b[15~", 1.5)
sh(s, "sent", (1, 12))
s.send(ALT_F, .6); print("REDIR:", status(s))
# draft only: new tab with target + request
s.send(b"\x0e", .5)
s.send(b"\x0c", .3); s.send(b"\x15", .1); s.send("http://127.0.0.1:%d" % op, .2); s.send(b"\r", .4)
s.send(b"GET /draft HTTP/1.1\r\nHost: x\r\n\r\n".replace(b"\r\n", b"\n"), .5)
sh(s, "draft", (1, 8))
s.send(ALT_F, .6); print("DRAFT:", status(s))
go_findings(s)
sh(s, "list", (1, 8))
print(olog(log))
# inspect evidence of F-1 (redirect)
s.send(b"\t", .3); 
for n in (1,2):
    s.send(b"\x1b[F", .3); s.send(b"\r", .6); sh(s, "ev req", (22, 30)); s.send(b"\x1b[1;3C", .5); sh(s, "ev resp", (22, 30))
    s.send(b"\x1b", .3); s.send(b"\t", .2);s.send(b"\x1b[Z", .3)
    break
s.kill()
