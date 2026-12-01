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
        import sqlite3
        try:
            db=sqlite3.connect(QA+"/data/projects/default/assets.sqlite")
            print("  stored states:", [r for r in db.execute("select id,state from jobs")])
        except Exception as e: print("  db err", e)
        print("  real scanners:", pg("nmap"), pg("ffuf"))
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
scenario("Ctrl+Q", lambda s: (s.send(b"\x11",.5), s.send(b"\r",.5)))
