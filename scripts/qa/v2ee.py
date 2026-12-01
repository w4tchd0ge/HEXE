import sys, os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v2lib.py")).read())
fresh()
op, log = vorigin()
s = mk(40, 120)
r = subprocess.run(["curl","-s","-m","60","-o","/dev/null","-w","%{size_download}","-x","http://127.0.0.1:%d"%s.port,"http://127.0.0.1:%d/big"%op],capture_output=True,text=True)
print("curl got", r.stdout); s.pump(1.5)
# also a 50MB upload
open(QA+"/up.bin","wb").write(os.urandom(50*1024*1024))
r = subprocess.run(["curl","-s","-m","60","-o","/dev/null","-w","%{size_download}","-x","http://127.0.0.1:%d"%s.port,"--data-binary","@"+QA+"/up.bin","http://127.0.0.1:%d/up"%op],capture_output=True,text=True)
print("curl up", r.stdout); s.pump(1.5)
s.send(b"\x1bp", .6); sh(s, "hist", (3, 10))
for y in (6, 7):
    s.click(30, y); s.pump(1.0); os.write(s.fd, ALT_F); s.pump(1.0); print(status(s))
go_findings(s); s.pump(1)
sh(s, "f", (2, 16))
for k in range(2):
    s.send(b"\t", .3); s.send(b"\x1b[F", .3)
    ey = [y+1 for y,l in enumerate(s.sc.lines()) if "Evidence " in l[62:] and "Exchange" in l]
    print("EVIDENCE ROW:", [s.sc.lines()[y-1][62:] for y in ey])
    s.send(b"\r", .8); sh(s, "viewer", (23, 40)); s.send(b"\x1b[1;3C", .8); sh(s, "viewer resp", (23, 40))
    s.send(b"\x1b", .3); s.send(b"\x1b[Z", .3)
    # next finding
    s.send(b"\x1b[Z", .3); s.send(b"\x1b[A", .5)
print("rss", s.rss(), s.alive())
os.remove(QA+"/up.bin")
s.kill()
