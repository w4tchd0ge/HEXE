import sys, os, subprocess, time, shutil
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "h3lib.py")).read())
shutil.rmtree(QA + "/data", ignore_errors=True)
oport = freeport()
org = subprocess.Popen([sys.executable, "-I", HERE + "/h3_origin.py", str(oport)], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
time.sleep(1)
s = S(40, 120)
try:
    for p in ("/rnd1", "/rnd2"):
        subprocess.run(["curl", "-s", "-o", "/dev/null", "-x", "http://127.0.0.1:%d" % s.port, "http://127.0.0.1:%d%s" % (oport, p)])
    s.send(ALT("2"), 1.0)
    s.click(30, 6, t=3.0)
    for l in s.sc.lines():
        if l.strip() and l.strip("│┃ ") != "": print(l[:120])
    s.click(30, 6, b=2, t=1.0)
    print([l[25:75] for l in s.sc.lines() if "Comparer (" in l]); s.send('\x1b',.3); s.click(30, 7, t=3.0); s.click(30, 7, b=2, t=1.0); print([l[25:75] for l in s.sc.lines() if "Comparer (" in l]); s.send('\x1b',.3); s.click(30, 7, b=2, t=1.0); print([l[25:75] for l in s.sc.lines() if "Comparer (" in l])
finally:
    s.kill(); org.kill()
