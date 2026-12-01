exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L9_lib.py")).read())
import subprocess as sp
mode = os.environ.get("MODE", "missing")
rows, cols = 24, 80
SC = '[[include]]\nhost = "127.0.0.1"\n\n[[include]]\nhost = "10.0.0.0/24"\n\n[[exclude]]\nhost = "10.0.0.5"\n'
h = l9boot(rows, cols, scope=SC, fake=(mode != "missing"))
nmap_xml(J + "/scan.xml", [(22, "ssh", False)])
to_services(h)
if mode == "missing":
    h.send(b"n", .6)
    h.send(ENTER, 1.5)
    show(h, 1, rows, "n with nmap missing")
    h.send(b"\x1b", .4)
    import_file(h, J + "/scan.xml")
    sel(h, 22)
    h.send(b"\x1bm", .8)
    for x, y in h.find(r"Rescan host"):
        pass
    h.send(b"\x1b", .3)
    h.click(10, 5, b=2, t=.6)
    show(h, 1, rows, "host menu, nmap missing")
    for x, y in h.find(r"Rescan host"):
        h.click(x + 2, y, t=.8)
        show(h, 1, rows, "rescan submenu, nmap missing")
        h.send(ENTER, 1.0)
        show(h, 1, rows, "after choose")
        break
elif mode == "excluded":
    h.send(b"n", .6)
    h.send(b"\x7f" * 80, .1)
    h.send(b"10.0.0.5", .2)
    h.send(ENTER, 1.0)
    show(h, 5, 18, "excluded")
    h.send(b"\x7f" * 80, .1)
    h.send(b"10.0.0.0/29", .2)
    h.send(ENTER, 1.0)
    show(h, 5, 18, "cidr containing excluded")
elif mode == "kill":
    open(J + "/bin/nmap", "w").write("#!/bin/sh\nif [ \"$1\" = --version ]; then echo 'Nmap 7.94'; exit 0; fi\necho '<nmaprun>'\nsleep 600\n")
    h.send(b"n", .6)
    h.send(ENTER, 1.0)
    h.send(ENTER, 1.5)
    killed = []
    for d in os.listdir("/proc"):
        if not d.isdigit():
            continue
        try:
            st = open("/proc/%s/stat" % d).read().rsplit(")", 1)[1].split()
            ppid = int(st[1])
            cmd = open("/proc/%s/cmdline" % d).read()
        except OSError:
            continue
        if ppid == h.pid and J + "/bin/nmap" in cmd:
            for d2 in os.listdir("/proc"):
                try:
                    if d2.isdigit() and int(open("/proc/%s/stat" % d2).read().rsplit(")", 1)[1].split()[1]) == int(d):
                        os.kill(int(d2), 9)
                except OSError:
                    pass
            os.kill(int(d), 9)
            killed.append(d)
    print("killed (children of our hexe only)", killed)
    h.pump(2)
    print("STATUS", h.lines()[-1].strip())
    h.send(b"\x1bJ", 1.0)
    show(h, 1, 20, "jobs after kill -9")
elif mode == "rapid":
    for _ in range(40):
        h.send(b"n", .02)
        h.send(b"x", .01)
        h.send(b"\x1b", .02)
        h.send(b"\t", .01)
    h.pump(1)
    show(h, 1, rows, "after rapid")
print("alive", h.alive())
h.quit()
