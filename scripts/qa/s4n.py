import os, signal
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "s4lib.py")).read())
def scenario(name, action):
    fresh('[[include]]\nhost = "10.0.0.0/8"\n')
    fake("nmap", TREE % 'true')
    s = mk(30, 100, jobs_cfg="kill_grace_ms = 1000\n")
    try:
        tools(s); run_job(s, "nmap", "10.0.0.1"); confirm(s, 2.5)
        n0 = len(alive())
        action(s)
        t0 = time.time()
        while time.time() - t0 < 8 and alive():
            try: s.pump(.2)
            except OSError: pass
            time.sleep(.1)
        left = alive()
        check("%s: nothing survives (had %d)" % (name, n0), not left, left)
        try:
            p, st = os.waitpid(s.pid, os.WNOHANG); print("  hexe status", p, st)
        except ChildProcessError: print("  hexe gone")
        print("  screen tail:", s.sc.lines()[-1][:80])
    finally:
        reap_all(); kill(s)
def main_pid():
    for n, p in alive():
        if n == "main": return p
scenario("SIGTERM hexe", lambda s: os.kill(s.pid, signal.SIGTERM))
scenario("SIGINT hexe", lambda s: os.kill(s.pid, signal.SIGINT))
scenario("SIGHUP hexe", lambda s: os.kill(s.pid, signal.SIGHUP))
scenario("pty closed", lambda s: os.close(s.fd))
scenario("ctrl+c in hexe", lambda s: s.send(b"\x03", 1))
def killmain(s):
    os.kill(main_pid(), 9); s.pump(2.5)
    print("  after kill -9 main:", [a for a in alive()])
    sh(s, "after kill main", (1, 24))
scenario("kill -9 of tool main process", killmain)
# kill -9 hexe itself (cannot be handled): report orphans
fresh('[[include]]\nhost = "10.0.0.0/8"\n'); fake("nmap", TREE % 'true')
s = mk(30, 100)
tools(s); run_job(s, "nmap", "10.0.0.1"); confirm(s, 2.5)
os.kill(s.pid, 9); time.sleep(3)
print("INFO kill -9 hexe: orphans alive:", alive())
reap_all()
