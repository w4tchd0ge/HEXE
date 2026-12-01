exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s5lib.py")).read())
cols = int(os.environ.get("COLS", "80")); rows = int(os.environ.get("ROWS", "24"))
FX = J + "-fx/"
CANARY = "CanaryS3cret9x"
SECRET_ARGS = "user=admin,pass=%s,smbpass=%sSMB,creds.global=admin:%sG" % (CANARY, CANARY, CANARY)


def mkfx():
    os.makedirs(FX, exist_ok=True)
    def host(addr, ports, name=None):
        ps = "".join('<port protocol="tcp" portid="%d"><state state="open"/><service name="%s" product="py" %smethod="probed" conf="10"/>%s</port>\n' % (p, n, 'tunnel="ssl" ' if t else "", sc) for p, n, t, sc in ports)
        hn = '<hostnames><hostname name="%s" type="user"/></hostnames>' % name if name else ""
        return '<host><status state="up"/><address addr="%s" addrtype="ipv4"/>%s<ports>\n%s</ports></host>\n' % (addr, hn, ps)
    script = '<script id="ssl-cert" output="Subject: commonName=localhost"/><script id="http-title" output="Welcome"/>'
    def doc(hosts, args="nmap -sV 127.0.0.1"):
        return '<?xml version="1.0"?>\n<nmaprun scanner="nmap" args="%s" start="1793527200" version="7.94" xmloutputversion="1.05">\n%s</nmaprun>\n' % (args, hosts)
    def w(n, d, mode="w"): open(FX + n, mode).write(d)
    w("real.xml", doc(host("127.0.0.1", [(443, "https", True, script), (22, "ssh", False, ""), (80, "http", False, "")], "localhost") + host("127.0.0.2", [(8080, "http", False, "")])))
    w("secret.xml", doc(host("127.0.0.1", [(80, "http", False, "")]), "nmap --script-args %s -sV 127.0.0.1" % SECRET_ARGS))
    w("two.xml", doc(host("127.0.0.3", [(25, "smtp", False, "")])))
    w("cut.xml", doc(host("127.0.0.1", [(80, "http", False, "")]))[:-60])
    w("cutmid.xml", doc(host("127.0.0.1", [(80, "http", False, "")]))[:150])
    w("normal_nohost.nmap", "# Nmap 7.94 scan initiated Sat Nov  7 10:00:00 2026 as: nmap -oN x.nmap 127.0.0.1\n# Nmap done at Sat Nov  7 10:00:01 2026 -- 1 IP address (0 hosts up) scanned in 1.0 seconds\n")
    w("normal_hosts.nmap", "# Nmap 7.94 scan initiated Sat Nov  7 10:00:00 2026 as: nmap -oN x.nmap 127.0.0.1\nNmap scan report for localhost (127.0.0.1)\nHost is up (0.0001s latency).\nPORT   STATE SERVICE\n80/tcp open  http\n\n# Nmap done at x\n")
    w("ffuf.json", '{"commandline":"ffuf -u http://127.0.0.1/FUZZ","results":[{"url":"http://127.0.0.1/a","status":200}]}')
    w("u16.xml", doc(host("127.0.0.7", [(80, "http", False, "")])).encode("utf-16"), "wb")
    w("u32.txt", "hello".encode("utf-32"), "wb")
    w("bin.dat", bytes(range(256)) * 20, "wb")
    w("empty.xml", "")
    w("zoned.xml", doc(host("127.0.0.1", [(80, "http", False, ""), (99999, "x", False, ""), (0, "y", False, "")]) + '<host><status state="up"/><address addr="fe80::1%eth0" addrtype="ipv6"/><ports/></host><host><status state="down"/><address addr="127.0.0.9" addrtype="ipv4"/></host>'))
    w("down.xml", doc('<host><status state="down"/><address addr="127.0.0.9" addrtype="ipv4"/></host>'))
    big = "".join(host("10.%d.%d.%d" % (i // 65536, (i // 256) % 256, i % 256), [(80, "http", False, "")]) for i in range(1, 5001))
    w("big.xml", doc(big))


def fake_nmap(xmlname, extra="", sleep=0):
    open(J + "/bin/nmap", "w").write('''#!/bin/bash
[ "$1" = "--version" ] && { echo "Nmap version 7.94SVN ( https://nmap.org )"; exit 0; }
echo "ARGS: $*" >&2
%s
sleep %s
cat %s
''' % (extra, sleep, FX + xmlname)); os.chmod(J + "/bin/nmap", 0o755)
    for t in ("sleep", "cat"):
        if not os.path.exists(J + "/bin/" + t): os.symlink("/bin/" + t, J + "/bin/" + t)
