#!/usr/bin/env python3
"""Full-disk simulation (RLIMIT_FSIZE, SIGXFSZ ignored). Diagnose hang when typing a big edit."""
import os, resource, signal, faulthandler
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v0lib.py")).read())
faulthandler.dump_traceback_later(60, exit=True)
reset()
os.makedirs(CFG); open(CFG + "/config.toml", "w").write('[proxy]\nlisten = "127.0.0.1:18940"\n')
ptyrun(["--project", "acme"], 1.5)
def cpu(pid):
    f = open("/proc/%d/stat" % pid).read().rsplit(")", 1)[1].split(); return int(f[11]) + int(f[12])
def limited(n, args, r=30, c=120):
    pid, fd = pty.fork()
    if pid == 0:
        signal.signal(signal.SIGXFSZ, signal.SIG_IGN); resource.setrlimit(resource.RLIMIT_FSIZE, (n, n))
        os.execve(BIN, [BIN] + BASE + args, ENV)
    winsize(fd, r, c)
    x = S.__new__(S); x.pid, x.fd, x.r, x.c = pid, fd, r, c; x.scr = Screen(r, c); x.raw = b""; x.dead = False
    x.pump(.5); x.kbd(); x.pump(1.0); return x
lim = int(sys.argv[1]) if len(sys.argv) > 1 else 20000
s = limited(lim, ["--project", "acme"])
print("limit", lim, "alive", s.alive(), "cpu", cpu(s.pid))
s.send(b"\x1b3", .5); s.send(b"\x0e", .3)
for i in range(40):
    c0 = cpu(s.pid); s.send("A" * 100, .3)
    if i % 5 == 0: print(i, "cpu ticks +", cpu(s.pid) - c0, "alive", s.alive(), s.grep("!|✗")[-1:])
s.pump(2); print("alive", s.alive(), s.grep("!|✗")[-2:])
print("quit", s.quit())
print({f: os.path.getsize(DATA + "/projects/acme/" + f) for f in os.listdir(DATA + "/projects/acme")})
