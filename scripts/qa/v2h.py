import sys, os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v2lib.py")).read())
fresh()
op, log = vorigin()
s = mk(40, 120)
curl(s, "http://127.0.0.1:%d/a/b?x=1" % op)
s.send(b"\x1bp"); s.click(30, 6)
s.send(b"\x12", .8); s.send(b"\x1bR", .6)
sh(s, "recast", (1, 40))
s.send(b"\x1b[15~", 1.0)
sh(s, "sent", (1, 8)); print(tool_of(s))
s.send(ALT_F, .5); print("NOEDIT:", status(s))
# edit request: click in request editor, type
s.click(10, 6); s.send(b"\x1b[F", .2); s.send(b"EDITED", .3)
sh(s, "edited", (1,12))
s.send(ALT_F, .5); print("EDIT:", status(s), tool_of(s))
print(olog(log))
go_findings(s)
s.send(b"\t", .3); s.send(b"\x1b[F", .3); s.send(b"\r", .6)
sh(s, "viewer F-2", (22, 40))
s.send(b"\x1b[1;3C", .5); sh(s, "resp", (22, 40))
# new draft tab
s.send(b"\x1bR", .5); s.send(b"\x0e", .5); sh(s, "newtab", (1,12))
s.send(ALT_F, .6); print("DRAFT:", status(s))
go_findings(s); s.send(b"\t", .3); s.send(b"\x1b[F", .3);
sh(s, "f3", (1,16))

s.kill()
