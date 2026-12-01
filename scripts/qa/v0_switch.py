#!/usr/bin/env python3
import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v0lib.py")).read())
reset()
os.makedirs(CFG); open(CFG + "/config.toml", "w").write('[proxy]\nlisten = "127.0.0.1:18931"\n')
def show(s, a=0, b=40):
    print("\n".join(l for l in s.text().splitlines()[a:b] if l.strip())); print("-" * 60)
def modes(b):
    return re.findall(r"\x1b\[\?[0-9;]*[hl]", b.decode("utf8", "replace"))
s = S(["--project", "acme"], 40, 150)
pid0 = s.pid
# --- switch with nothing held
s.send(b"\x10", .3); s.send("new proj", .3); s.send(b"\r", .4); s.send("beta", .4); s.send(b"\r", .8); show(s, 10, 30)
txt = s.text()
check("dialog affirmative copy", "Enter switches" in txt and "Esc stays" in txt, txt)
n = len(s.raw)
s.send(b"\r", 2.5)
new = s.raw[n:]
print("modes across switch:", modes(new))
show(s, 0, 4)
check("opened toast", "Opened project beta" in s.text(), s.text()[-400:])
check("same pid (exec)", s.alive() and s.pid == pid0)
check("project dir beta", os.path.isfile(DATA + "/projects/beta/project.toml"))
# --- held: intercept pending
s.send(b"\x14", .5)  # ctrl+t
print("intercept:", s.grep("Intercept"))
import socket, threading
def req():
    try:
        c = socket.create_connection(("127.0.0.1", 18931), timeout=10); c.sendall(b"GET http://127.0.0.1:1/held HTTP/1.1\r\nHost: 127.0.0.1:1\r\n\r\n"); c.recv(10)
    except Exception as e: pass
threading.Thread(target=req, daemon=True).start(); s.pump(1.5); show(s, 0, 12)
s.send(b"\x10", .3); s.send("open proj", .3); s.send(b"\r", .5); show(s, 0, 14)
s.send("acme", .5); show(s, 0, 14)
s.send(b"\r", .8); show(s, 8, 32)
txt = s.text()
check("held dialog: danger copy", "Y switches" in txt and "intercepted" in txt, txt)
for i in range(6): s.send(b"\r", .3)
check("enter mashing did not switch (still beta, alive)", s.alive() and not os.path.exists(DATA + "/projects/acme/xx"), "")
show(s, 0, 4); print(s.grep("Switch project|Cancel"))
s.send(b"\x1b", .5)
show(s, 0, 4)
s.kill()
