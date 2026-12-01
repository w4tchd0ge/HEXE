#!/usr/bin/env python3
"""S2/S3 QA: writes hostile nmap XML fixtures + fake tools. usage: s23_fixtures.py OUTDIR"""
import os, sys
from xml.sax.saxutils import quoteattr
out = sys.argv[1]; os.makedirs(out + "/bin", exist_ok=True)
HOSTILE = [
    ("-oX /tmp/x", "user"), (";rm -rf ~", "user"), ("--script=evil", "user"),
    ("a\x1b]52;c;aGk=\x07", "user"), ("foo bar", "user"), ("a" * 300, "user"),
    ("evil\u202egpj.exe", "user"), ("x`id`.test", "user"), ("$(id).test", "user"),
    ("a/b.test", "user"), ("-leading.test", "user"), ("a\nb.test", "user"),
]
def svc(port, name, tunnel=None, product="", banner=""):
    t = ' tunnel="ssl"' if tunnel else ""
    return ('<port protocol="tcp" portid="%d"><state state="open" reason="syn-ack"/><service name="%s" product=%s%s method="probed" conf="10"/>'
            '<script id="banner" output=%s/></port>' % (port, name, quoteattr(product), t, quoteattr(banner)))
def esc_attr(s):  # quoteattr leaves control chars; encode numeric refs
    return "".join(c if (c >= " " and c != "\x7f") else "&#x%x;" % ord(c) for c in s)
def q(s): return '"' + esc_attr(quoteattr(s)[1:-1]) + '"'
hosts = []
def host(ip, names, ports, state="up"):
    hn = "".join('<hostname name=%s type=%s/>' % (q(n), q(t)) for n, t in names)
    hosts.append('<host><status state="%s"/><address addr="%s" addrtype="ipv4"/><hostnames>%s</hostnames><ports>%s</ports></host>' % (state, ip, hn, "".join(ports)))
SERV = lambda: [svc(80, "http", product="Apache\x1b[31m", banner="hi\x1b]52;c;aGk=\x07 \u202e rtl"), svc(443, "http", tunnel=1, product="nginx"), svc(25, "smtp", product="Postfix"), svc(22, "ssh", product="OpenSSH"), svc(445, "microsoft-ds"), svc(3389, "ms-wbt-server")]
def svc2(port,name,tunnel=None,product="",banner=""):
    s = svc(port,name,tunnel,product,banner); return "".join(c if (c >= " " and c != "\x7f") else "&#x%x;" % ord(c) for c in s)
SERV = lambda: [svc2(80, "http", product="Apache\x1b[31m", banner="hi\x1b]52;c;aGk=\x07 \u202e rtl"), svc2(443, "http", tunnel=1, product="nginx"), svc2(25, "smtp", product="Postfix"), svc2(22, "ssh", product="OpenSSH"), svc2(445, "microsoft-ds"), svc2(3389, "ms-wbt-server")]
# 10.. valid host with a good user name and hostile PTR
host("192.0.2.10", [("www.example.test", "user"), ("-oX /tmp/x", "PTR")], SERV())
for i, (n, t) in enumerate(HOSTILE):
    host("192.0.2.%d" % (20 + i), [(n, t)], SERV())
host("192.0.2.40", [], SERV())                          # no names: IP
host("192.0.2.41", [("ptr.example.test", "PTR")], SERV())  # valid LDH but unverified PTR
host("192.0.2.42", [("a.example.test", "user")], SERV())
hosts_xml = "".join(hosts)
open(out + "/hostile.xml", "w", encoding="utf-8").write(
    '<?xml version="1.0"?>\n<nmaprun scanner="nmap" args="nmap -sV 192.0.2.0/24" start="1793527200" version="7.94">%s</nmaprun>' % hosts_xml)
# plain updated variant: one new port on .10, .42 port 80 gone
host_old = hosts[:]  # unused
upd = ['<host><status state="up"/><address addr="192.0.2.10" addrtype="ipv4"/><hostnames><hostname name="www.example.test" type="user"/></hostnames><ports>%s</ports></host>' % "".join([svc2(80, "http", product="Apache 2"), svc2(8443, "http", tunnel=1, product="alt")])]
open(out + "/update.xml", "w").write('<?xml version="1.0"?>\n<nmaprun scanner="nmap" args="nmap -sV 192.0.2.10" start="1793527900" version="7.94">%s</nmaprun>' % "".join(upd))
open(out + "/garbage.xml", "wb").write(b"\x00\xff\xfe not xml at all <<<")
# fake tools
for t in ["nmap", "ffuf", "sslscan", "nxc", "swaks", "smtp-user-enum"]:
    p = out + "/bin/" + t
    open(p, "w").write('#!/usr/bin/env python3\nimport sys,os\nopen(os.environ.get("S23_ARGV", %r),"ab").write(("%s"+"\\0".join(sys.argv[1:])+"\\n").encode("utf-8","surrogateescape"))\nprint("fake %s ran")\nprint("args:", sys.argv[1:])\n' % (out + "/argv.log", t + "\\t", t))
    os.chmod(p, 0o755)
print("ok")

# scope-verb fixture: multi-address host, name-only hosts, v6
def hx(addrs, names, ports):
    a = "".join('<address addr="%s" addrtype="%s"/>' % (x, "ipv6" if ":" in x else "ipv4") for x in addrs)
    hn = "".join('<hostname name=%s type=%s/>' % (q(n), q(t)) for n, t in names)
    return '<host><status state="up"/>%s<hostnames>%s</hostnames><ports>%s</ports></host>' % (a, hn, "".join(ports))
H = [
    hx(["192.0.2.50", "2001:db8::50"], [("multi.example.test", "user"), ("evil-ptr.example.test", "PTR")], [svc2(80, "http")]),
    hx([], [("noaddr.example.test", "user")], [svc2(80, "http")]),
    hx([], [("ptronly.example.test", "PTR")], [svc2(80, "http")]),
    hx(["2001:db8::60"], [], [svc2(443, "http", tunnel=1), svc2(80, "http")]),
    hx(["192.0.2.61"], [("-oX /tmp/x", "PTR")], [svc2(80, "http")]),
]
open(out + "/scopes.xml", "w").write('<?xml version="1.0"?>\n<nmaprun scanner="nmap" args="nmap -sV x" start="1793527200" version="7.94">%s</nmaprun>' % "".join(H))
# many hosts (10k) for load
with open(out + "/big.xml", "w") as f:
    f.write('<?xml version="1.0"?>\n<nmaprun scanner="nmap" args="nmap -sV 10.0.0.0/16" start="1793527200" version="7.94">')
    for i in range(10000):
        f.write('<host><status state="up"/><address addr="10.%d.%d.%d" addrtype="ipv4"/><hostnames><hostname name="h%d.big.test" type="PTR"/></hostnames><ports><port protocol="tcp" portid="80"><state state="open"/><service name="http" product="x"/></port><port protocol="tcp" portid="22"><state state="open"/><service name="ssh"/></port></ports></host>' % (i // 65025, (i // 255) % 255, i % 255 + 1, i))
    f.write('</nmaprun>')
