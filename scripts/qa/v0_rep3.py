#!/usr/bin/env python3
import os, json, subprocess, copy
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v0lib.py")).read())
reset()
os.makedirs(CFG); open(CFG + "/config.toml", "w").write('[proxy]\nlisten = "127.0.0.1:18934"\n')
os.makedirs(QA + "/www"); open(QA + "/www/index.html", "w").write("hello-origin")
srv = subprocess.Popen([sys.executable, "-I", "-m", "http.server", "18935", "--bind", "127.0.0.1", "-d", QA + "/www"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
time.sleep(1)
def show(s, a=0, b=40):
    print("\n".join(l for l in s.text().splitlines()[a:b] if l.strip())); print("-" * 60)
P = DATA + "/projects"
try:
    s = S(["--project", "rp"], 40, 140)
    s.send(b"\x1b3", .6); s.send(b"\x0e", .4)
    s.send(b"\x0c", .5); show(s, 0, 4)
    s.send(b"\x15", .2); s.send("http://127.0.0.1:18935", .4); show(s, 0, 4)
    s.send(b"\r", .4); show(s, 0, 4)
    s.send("GET /index.html HTTP/1.1\r\nHost: 127.0.0.1:18935\r\n\r\n", .4)
    s.send(b"\x1b[32;5u", 2)
    show(s, 0, 30)
    s.pump(2.5); s.quit()
    s = S(["--project", "rp"], 40, 140); s.send(b"\x1b3", .8); show(s, 0, 30)
    s.quit()
finally:
    srv.kill()
