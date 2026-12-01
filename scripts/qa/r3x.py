import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r3lib.py")).read())
CPAL = b"\x1b[112;6u"
s = boot(paths=(), rows=40, cols=120)
op = s.op
s.click(5, 2, t=.6)   # Intercept sub-tab
s.send(b"\x14", .5)   # ctrl+t intercept on
s.send(CPAL, .5); s.send("intercepting responses", .5); s.send(b"\r", .7)
p = subprocess.Popen(["curl", "-s", "-m", "30", "-x", "http://127.0.0.1:%d" % s.port, "-o", "/dev/null", "http://127.0.0.1:%d/lines.txt" % op]); _procs.append(p)
s.pump(1.0); print(pane(s, 1, 40))
s.send(b"\x06", 1.2)  # ctrl+f forward request
print(pane(s, 1, 40))
e6_at(s, "intercept held response", "line01", 118, dx0=5, dx1=18, dy=2)
s.send(b"\x06", 1.0); s.kill()
