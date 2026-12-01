import os, sqlite3, re
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "s4lib.py")).read())
fresh('[[include]]\nhost = "10.0.0.0/8"\n')
fake("nmap", TREE % 'true')
s = mk(30, 120, jobs_cfg="kill_grace_ms = 1500\nmax_concurrent = 3\nper_host_concurrent = 1\ntimeout_secs = 0\n")
def quick(host):
    s.send(b"n", .15); s.send(b"\x15", .02); s.send(host.encode(), .05); s.send(ENTER, .25); s.send(ENTER, .35)
def counts():
    t = s.sc.text(); return t.count("● running"), t.count("◷ queued")
try:
    tools(s)
    for i in range(1, 7): quick("10.0.0.%d" % i)
    s.pump(1.5); sh(s, "6 distinct hosts, max 3", (1, 14))
    check("global concurrency 3", counts()[0] == 3, counts())
    print("procs:", len(alive()))
    # same host
    for i in range(4): quick("10.0.0.1")
    s.pump(1.0); sh(s, "same host", (1, 14))
    # fill queue to >30
    for i in range(30): quick("10.0.0.9")
    s.pump(1.5); sh(s, "flooded", (1, 14))
    print("toast:", s.sc.lines()[-1])
    # count jobs via db later
finally:
    s.send(b"\x11", .5); s.send(ENTER, .1)
    t0 = time.time()
    while time.time() - t0 < 15:
        s.pump(.2)
        try:
            p, st = os.waitpid(s.pid, os.WNOHANG)
            if p: break
        except ChildProcessError: break
    print("exit after %.1fs" % (time.time() - t0))
    time.sleep(.5)
    print("survivors:", alive(), pg("sleep 777"))
    reap_all()
db = sqlite3.connect(QA + "/data/projects/default/assets.sqlite")
cols = [r[1] for r in db.execute("pragma table_info(jobs)")]
print(cols)
for r in db.execute("select status, count(*) from jobs group by 1"): print(r)
