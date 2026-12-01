exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s5lib.py")).read())
# flood / dribble tools via the Tools tab (fake nmap). usage: python3 L2_i.py flood|dribble|longline|manylines
mode = sys.argv[1]
h = s5boot(int(os.environ.get("ROWS", "24")), int(os.environ.get("COLS", "80")), cfg_extra="[jobs]\ntimeout_secs = 120\n")
os.symlink("/bin/sleep", J + "/bin/sleep")
BODY = {
 "flood": r'''for ((i=0;i<100000;i++)); do printf '\033[2K\rprogress %d of 100000 ::\r' $i; done; echo finished''',
 "dribble": r'''for ((i=0;i<3000;i++)); do printf 'x'; sleep 0.005; done; echo; echo end''',
 "longline": r'''head -c 20000000 /dev/zero | tr '\0' 'A'; echo; echo end''',
 "manylines": r'''for ((i=0;i<300000;i++)); do echo "line $i some text here"; done''',
}[mode]
for t in ("head", "tr"): os.symlink("/usr/bin/" + t, J + "/bin/" + t)
open(J + "/bin/nmap", "w").write("#!/bin/bash\n" + BODY + "\n"); os.chmod(J + "/bin/nmap", 0o755)
h.goto("Tools"); h.send(b"n", .6); h.send(b"127.0.0.1", .2); h.send(ENTER, .6); h.send(ENTER, .3)


def cpu():
    t = open("/proc/%d/stat" % h.pid).read().split()
    return (int(t[13]) + int(t[14])) / os.sysconf("SC_CLK_TCK")


def rss():
    for l in open("/proc/%d/status" % h.pid):
        if l.startswith("VmRSS"): return int(l.split()[1]) // 1024
    return -1


c0 = cpu(); t0 = time.time()
for i in range(12):
    t1 = time.time()
    h.send(b"\x10", 0); ok = h.wait("Command palette", 10); lat = round(time.time() - t1, 2)
    h.send(b"\x1b", .3)
    print("t=%.1f cpu=%.1fs rss=%dMB palette-latency=%s ok=%s alive=%s | %s" % (time.time() - t0, cpu() - c0, rss(), lat, ok, h.alive(), h.lines()[3][:70].strip()))
    h.pump(1)
h.pump(5); show(h, 1, 24, "end")
print("cpu total %.1fs over %.1fs" % (cpu() - c0, time.time() - t0))
h.quit()
