import os, sqlite3
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "s4lib.py")).read())
fresh('[[include]]\nhost = "10.0.0.0/8"\n')
# 1. missing tool
s = mk(30, 100, jobs_cfg="kill_grace_ms = 1500\ntimeout_secs = 4\nmax_concurrent = 2\nper_host_concurrent = 1\n")
try:
    tools(s)
    run_job(s, "nmap", "10.0.0.1"); confirm(s, 1.5)
    sh(s, "missing nmap", (1, 30))
    check("missing msg", has(s, "nmap is not installed (not found on PATH)") and has(s, "r runs the job again"))
    check("toast not installed", has(s, "not installed") )
    fake("nmap", TREE % 'true')
    s.send(b"r", .8); sh(s, "r again", (9, 24))
    check("r shows confirm", has(s, "Run nmap?"))
    s.send(ENTER, 2.0); sh(s, "rerun", (1, 20))
    check("rerun running", has(s, "running"))
    # timeout 4s
    s.pump(5); sh(s, "after timeout", (1, 24))
    check("timed out", has(s, "timed out"))
    s.pump(2)
    check("tree dead after timeout", not alive(), alive())
    # 2. quit with running jobs
    run_job(s, "nmap", "10.0.0.2"); confirm(s, 1.5)
    run_job(s, "nmap", "10.0.0.3"); confirm(s, 1.5)
    run_job(s, "nmap", "10.0.0.3"); confirm(s, 1.5)
    sh(s, "3 jobs: 2 concurrent, 3rd per-host queue", (1, 9))
    print("alive:", len(alive()))
    s.send(b"\x11", .8); sh(s, "quit dialog", (9, 24))
    t0 = time.time(); s.send(ENTER, .1)
    while time.time() - t0 < 15:
        s.pump(.2)
        try:
            p, st = os.waitpid(s.pid, os.WNOHANG)
            if p: s.dead = True; break
        except ChildProcessError: break
    print("hexe exit after %.1fs" % (time.time() - t0), "dead", s.dead)
    time.sleep(.5)
    check("no survivors after quit", not alive(), alive())
    print("leftover sleeps:", pg("sleep 777"))
finally:
    reap_all(); kill(s)
db = sqlite3.connect(QA + "/data/projects/default/assets.sqlite")
for t, in db.execute("select name from sqlite_master where type='table' and name like '%job%'"): print("table", t)
