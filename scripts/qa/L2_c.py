exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s5lib.py")).read())
# Burst + user-warning-vs-background toast. usage: COLS= ROWS= TAB=Proxy python3 L2_c.py [burst|warn] [FAIL=1]
cols = int(os.environ.get("COLS", "80")); rows = int(os.environ.get("ROWS", "24")); tab = os.environ.get("TAB", "Proxy")
what = sys.argv[1] if len(sys.argv) > 1 else "burst"
nfail = int(os.environ.get("FAIL", "1"))
N = int(os.environ.get("JOBS", "6"))
h = s5boot(rows, cols, cfg_extra="[jobs]\nmax_concurrent = 16\nper_host_concurrent = 16\n")
os.symlink("/bin/sleep", J + "/bin/sleep")
os.symlink("/bin/cat", J + "/bin/cat")
# job i fails when its counter <= FAIL
open(J + "/bin/subfinder", "w").write('#!/bin/bash\nn=$(cat %s/cnt 2>/dev/null || echo 0); n=$((n+1)); echo $n > %s/cnt\nwhile [ ! -e %s/go ]; do sleep 0.1; done\necho a.example.test\n[ $n -le %d ] && exit 2\nexit 0\n' % (J, J, J, nfail))
os.chmod(J + "/bin/subfinder", 0o755)
h.goto("Tools")
h.send(b"n", .6); h.clickt("subfinder", ymin=9, t=.4); h.send(b"\t", .2); h.send(b"localhost", .2); h.send(ENTER, .6); h.send(ENTER, .6)
for i in range(N - 1):
    h.send(b"n", .4); h.clickt("subfinder", ymin=9, t=.3); h.send(b"\t", .1); h.send(ENTER, .4); h.send(ENTER, .4)
show(h, 1, 8, "queued")
t0 = time.time()
if tab != "Tools": h.goto(tab)
if tab == "Target": to_services(h)
seen = []; GO = int(os.environ.get("GO", "5"))
for i in range(int(os.environ.get("NS", "60"))):
    h.pump(.2)
    if i == GO: open(J + "/go", "w").close()
    if what == "warn" and i == int(os.environ.get("WARN_AT", "-1")):
        # user-caused warning: Proxy Forward with nothing pending, or whatever the caller keys
        exec(os.environ["WARNCODE"])
    b = h.lines()[rows - 1].strip()
    if not seen or seen[-1][1] != b: seen.append((round(time.time() - t0, 1), b)); print(seen[-1])
h.send(b"\x1bJ", 1.0); show(h, 1, 14, "after M-Sh-J")
h.quit()
