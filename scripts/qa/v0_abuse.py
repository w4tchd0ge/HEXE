#!/usr/bin/env python3
import os, json
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v0lib.py")).read())
reset()
os.makedirs(CFG); open(CFG + "/config.toml", "w").write('[proxy]\nlisten = "127.0.0.1:18933"\n')
def rss(pid):
    try: return int([l for l in open("/proc/%d/status" % pid) if l.startswith("VmRSS")][0].split()[1]) // 1024
    except Exception: return -1
P = DATA + "/projects"
os.makedirs(QA + "/real"); os.makedirs(P, exist_ok=True)
os.symlink(QA + "/real", P + "/sym")
st, t = ptyrun(["--project", "sym"], 2); print("symlink name:", st, repr(t[-200:]))
os.symlink(QA + "/real", QA + "/symlink")
st, t = ptyrun(["--project", QA + "/symlink"], 2); print("symlink path:", st, repr(t[-200:]))
print(" real now:", os.listdir(QA + "/real"))
d = P + "/fifo"; os.makedirs(d); os.mkfifo(d + "/project.lock")
st, t = ptyrun(["--project", "fifo"], 3); print("fifo lock:", st, repr(t[-200:]))
d = P + "/lnk"; os.makedirs(d); open(QA + "/victim", "w").write("keepme"); os.symlink(QA + "/victim", d + "/project.lock")
st, t = ptyrun(["--project", "lnk"], 2); print("symlink lock:", st, repr(t[-200:]), open(QA + "/victim").read())
s = S(["--project", "rp"], 40, 120); s.quit()
for f in os.listdir(P + "/rp"):
    if f.startswith("recast.json"): os.remove(P + "/rp/" + f)
open(QA + "/victim2", "w").write("[]")
os.symlink(QA + "/victim2", P + "/rp/recast.json")
s = S(["--project", "rp"], 40, 120); s.send(b"\x1b3", .5); s.send(b"\x0e", .5); s.send("hello", .3); s.pump(2.5); s.quit()
print("symlinked recast.json:", os.path.islink(P + "/rp/recast.json"), repr(open(QA + "/victim2").read()[:80]))
os.remove(P + "/rp/recast.json"); open(P + "/rp/recast.json", "w").write("{not json")
s = S(["--project", "rp"], 40, 120); print(" toast:", s.grep("epeater")[-2:]); s.quit()
print(" files:", sorted(f for f in os.listdir(P + "/rp") if "recast" in f))
for label, data in [("100k tabs", '{"version":1,"tabs":[' + ",".join(['{"x":1}'] * 100000) + ']}'),
                    ("deep nest", "[" * 200000), ("65MiB", " " * (65 * 1024 * 1024)),
                    ("60MiB valid-ish", '{"version":1,"tabs":[],"pad":"' + "a" * (60 * 1024 * 1024) + '"}')]:
    for f in os.listdir(P + "/rp"):
        if f.startswith("recast.json"): os.remove(P + "/rp/" + f)
    open(P + "/rp/recast.json", "w").write(data)
    s = S(["--project", "rp"], 40, 120); s.pump(1.5)
    print(label, "alive", s.alive(), "rss MB", rss(s.pid), "toast", s.grep("epeater|too large")[-1:])
    s.quit()
    print("  ", sorted(f for f in os.listdir(P + "/rp") if "recast" in f), os.path.getsize(P + "/rp/recast.json") if os.path.exists(P + "/rp/recast.json") else None)
os.system("rm -f %s/rp/recast.json*" % P)
ro = QA + "/rodata"; os.makedirs(ro); os.chmod(ro, 0o500)
s = S(["--data-dir", ro, "--config-dir", CFG, "--log-dir", LOG, "--project", "x"], 30, 100, base=False); s.pump(1)
print("rodata:", s.alive(), repr(s.text()[-300:])); s.kill()
os.chmod(ro, 0o700)
