import os, json
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v5lib.py")).read())
fresh()
s = mk(40, 120, env=dict(NOTOOLS))
op, log = vorigin(); s.op = op
curl(s, "http://127.0.0.1:%d/p/x?q=0" % op, "-H", "Authorization: Bearer SECRETTOKEN123", "-H", "Cookie: sid=COOKIESECRET")
curl(s, "http://127.0.0.1:%d/other/y?q=1" % op, "-H", "X-Api-Key: APIKEYSECRET", "-d", "pw=hunter2")
s.send(b"\x1bp"); s.click(30, 6); os.write(s.fd, ALT_F); s.pump(.5)
s.click(30, 7); os.write(s.fd, ALT_F); s.pump(.8)
go_findings(s)
show(s, "two findings")
pal(s, "Export findings")
s.send(b"\x1b[C", .2)  # format -> placeholder
show(s, "dlg")
s.kill()
