#!/usr/bin/env python3
"""G1 interactive daemon: holds a hexe pty; g1c.py sends commands over a unix socket.
usage: g1d.py DIR [rows cols]  (DIR gets cfg/ data/ log/ sock). Proxy on 127.0.0.1:18080."""
import sys, socket, os
_a = sys.argv; exec(open(os.path.join(os.path.dirname(os.path.abspath(_a[0])), "b7lib.py")).read()); sys.argv = _a
d = sys.argv[1]; r = int(sys.argv[2]) if len(sys.argv) > 2 else 40; c = int(sys.argv[3]) if len(sys.argv) > 3 else 120
for x in ("cfg", "data", "log", "home"): os.makedirs(d + "/" + x, exist_ok=True)
if not os.path.exists(d + "/cfg/config.toml"):
    open(d + "/cfg/config.toml", "w").write('[proxy]\nlisten = "127.0.0.1:18080"\nintercept_on_start = false\n')
ARGS[:] = ["--log-dir", d + "/log", "--config-dir", d + "/cfg", "--data-dir", d + "/data"]
os.environ["HOME"] = d + "/home"; os.environ["XDG_DATA_HOME"] = d + "/home/.local/share"; os.environ["XDG_CONFIG_HOME"] = d + "/home/.config"; os.environ["XDG_STATE_HOME"] = d + "/home/.local/state"
s = Sess(r, c); sock = d + "/sock"
if os.path.exists(sock): os.unlink(sock)
srv = socket.socket(socket.AF_UNIX); srv.bind(sock); srv.listen(1)
while True:
    cn, _ = srv.accept(); cmd = cn.makefile().readline().rstrip("\n")
    op, _, arg = cmd.partition(" "); out = ""
    try:
        if op == "k": s.send(arg.encode().decode("unicode_escape").encode("latin1"), .35)
        elif op == "u": s.send(arg.encode().decode("unicode_escape").encode("latin1").decode("utf8").encode("utf8"), .35)
        elif op == "c": x, y = map(int, arg.split()); s.send(clk(x, y), .35)
        elif op == "dc": x, y = map(int, arg.split()); s.send(clk(x, y), .02); s.send(clk(x, y), .35)
        elif op == "tc": x, y = map(int, arg.split()); [s.send(clk(x, y), .02) for _ in range(3)]; s.pump(.35)
        elif op == "rc": x, y = map(int, arg.split()); s.send(b"\x1b[<2;%d;%dM\x1b[<2;%d;%dm" % (x, y, x, y), .35)
        elif op == "w": x, y, up = arg.split(); s.send(wheel(int(x), int(y), up == "up"), .3)
        elif op == "resize": a, b = map(int, arg.split()); s.resize(a, b)
        elif op == "wait": s.pump(float(arg))
        elif op == "alive": out = "alive=%s\n" % s.alive()
        elif op == "kill9": os.kill(s.pid, 9); time.sleep(.5); s.alive(); s.raw += drain(s.fd, .3); out = "killed modes=%s canon,echo=%s\n" % (modes(s.raw)[-6:], termios_ok(s.fd))
        elif op == "quit": s.quit(); out = "exit %s modes=%s\n" % (s.finish(), modes(s.raw)[-8:])
        s.pump(.05)
    except Exception as e: out = "ERR %r\n" % e
    try: out += s.scr.text() + "\n"
    except Exception: pass
    cn.sendall(out.encode()); cn.close()
