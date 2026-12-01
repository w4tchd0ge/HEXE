import os, json, shutil
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v5lib.py")).read())
shutil.rmtree(HOME, ignore_errors=True); os.makedirs(HOME)
fresh()
s = mk(40, 120, env=dict(NOTOOLS))
op, log = vorigin(); s.op = op
curl(s, "http://127.0.0.1:%d/p/x?q=0" % op, "-H", "Authorization: Bearer SECRETTOKEN123", "-H", "Cookie: sid=COOKIESECRET")
curl(s, "http://127.0.0.1:%d/other/y?q=1" % op, "-H", "X-Api-Key: APIKEYSECRET", "-d", "pw=hunter2")
s.send(b"\x1bp"); s.click(30, 6); os.write(s.fd, ALT_F); s.pump(.5)
s.click(30, 7); os.write(s.fd, ALT_F); s.pump(.8)
go_findings(s)
DOWN=b"\x1b[B"; UP=b"\x1b[A"; RIGHT=b"\x1b[C"; LEFT=b"\x1b[D"
def dlg(): pal(s, "Export findings")
def toast(): print("STATUS:", status(s))
# 1 default markdown
dlg(); s.send(b"\r", 1.0); toast()
f = HOME + "/hexe-findings.md"
print(os.path.exists(f), os.path.exists(f) and mode(f), mode(HOME))
if os.path.exists(f):
    t = open(f).read(); print(t[:3000])
    for sec in ("SECRETTOKEN123","COOKIESECRET","APIKEYSECRET","hunter2"): print(sec, sec in t)
# 2 again -> replace confirm
dlg(); s.send(b"\r", .6); show(s, "replace confirm")
s.send(b"\x1b", .4); show(s, "after Esc on confirm")
s.send(b"\r", .6); show(s, "enter again")
s.send(b"y", .8); toast()
s.send(b"\x1b", .3)
# 3 JSON all, redact off by default
dlg(); s.send(RIGHT*2, .3); show(s, "json dlg")
s.send(b"\r", .8); toast(); print(hexe_files(HOME))
j = HOME + "/hexe-findings.json"
if os.path.exists(j):
    t = open(j).read(); print(len(t), mode(j)); 
    for sec in ("SECRETTOKEN123","COOKIESECRET","APIKEYSECRET","hunter2"): print(sec, sec in t)
s.kill()
