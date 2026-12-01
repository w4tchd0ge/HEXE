exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s6lib.py")).read())
import glob, stat
def leftovers():
    out = []
    for d in glob.glob(J + "/tmp/hexe-job-*"):
        for f in os.listdir(d): out.append((d.split("/")[-1], f, oct(os.stat(d + "/" + f).st_mode & 0o777), oct(os.stat(d).st_mode & 0o777)))
    return out
def pids():
    return subprocess.run(["pgrep", "-f", J + "/bin/nxc"], capture_output=True, text=True).stdout.split()
print("== kill -9")
h = s6boot(40, 120, kc="memory")
open(J + "/bin/sleepnow", "w").write("1")
nmap_xml(J + "/scan.xml", [(445, "microsoft-ds", False), (8080, "http", False)])
to_services(h); import_file(h, J + "/scan.xml")
setup_creds(h)
open_run(h, 3, 0); h.send(ENTER, 1.5)
print("running leftovers:", leftovers(), "pids", pids())
os.kill(h.pid, 9); os.waitpid(h.pid, 0); time.sleep(1.0)
print("after kill -9 leftovers:", leftovers(), "pids", pids())
for p in pids(): os.kill(int(p), 9)
h2 = s6boot(40, 120, kc="memory", keep=True); h2.pump(2.0)
print("after restart leftovers:", leftovers())
show(h2, 1, 6)
h2.quit()
