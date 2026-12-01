import os, sqlite3
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "s4lib.py")).read())
fresh('[[include]]\nhost = "10.0.0.0/8"\n')
fake("nmap", r'''echo hi; sleep 7787''')
s = mk(30, 100, jobs_cfg='temp_dir = "/nonexistent/zzz"\n')
try:
    tools(s); run_job(s, "nmap", "10.0.0.1"); confirm(s, 1.5)
    print("toast:", s.sc.lines()[-1])
    sh(s, "pane", (15, 22))
    click_text(s, "Results", ymin=15, t=.5); sh(s, "results", (15, 22))
finally:
    quit_(s); s.pump(1.5); kill(s)
db = sqlite3.connect(QA + "/data/projects/default/assets.sqlite")
for r in db.execute("select id,state,error from jobs"): print(r)
