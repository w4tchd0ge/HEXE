exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L14_lib2.py")).read())
# big import toast; kill -9 mid-import; restart; resize. usage: python3 L14_g.py [toast|kill]
mode = sys.argv[1] if len(sys.argv) > 1 else "toast"
h = s5boot(rows, cols, scope=SCOPE)
mkfx()
if mode == "kill":
    with open(FX + "huge.xml", "w") as f:
        f.write('<?xml version="1.0"?>\n<nmaprun scanner="nmap" args="nmap -sV 10.0.0.0/8" start="1793527200" version="7.94" xmloutputversion="1.05">\n')
        for i in range(1, 150001):
            f.write('<host><status state="up"/><address addr="10.%d.%d.%d" addrtype="ipv4"/><ports><port protocol="tcp" portid="80"><state state="open"/><service name="http"/></port><port protocol="tcp" portid="443"><state state="open"/><service name="https" tunnel="ssl"/></port></ports></host>\n' % (i // 65536, (i // 256) % 256, i % 256))
        f.write("</nmaprun>\n")
    print("huge bytes", os.path.getsize(FX + "huge.xml"))
to_services(h)
name = "big.xml" if mode == "toast" else "huge.xml"
h.send(b"i", .5); h.paste((FX + name).encode(), .3); h.send(ENTER, 0)
if mode == "toast":
    print("TOASTS:", watch(h, 8))
    show(h, 1, rows, "big")
    for r_, c_ in ((15, 60), (8, 20), (24, 80)):
        subprocess.run(["true"])
    # resize storm
    for (c_, r_) in ((60, 15), (20, 8), (200, 60), (80, 24)):
        h.size(r_, c_); h.pump(.4); print("resized", c_, r_, h.alive())
    h.pump(.5); show(h, 1, 24, "after resizes (80x24)")
    h.quit()
else:
    h.pump(float(os.environ.get("KILLAFTER", "0.4")))
    print("alive before kill:", h.alive()); os.kill(h.pid, signal.SIGKILL); h.pump(.5)
    h2 = H(rows, cols, extra=("--project", "default"))
    h2.goto("Target"); to_services(h2); h2.pump(1.5); show(h2, 1, rows, "after kill+restart")
    h2.send(b"i", .5); h2.paste((FX + "two.xml").encode(), .3); h2.send(ENTER, 1.5); show(h2, 1, rows, "import after restart")
    h2.quit()
