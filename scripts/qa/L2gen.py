import os, sys
D = sys.argv[1]
os.makedirs(D, exist_ok=True)
def w(n, s, mode="w"):
    open(D + "/" + n, mode).write(s)
HEAD = '<?xml version="1.0" encoding="UTF-8"?>\n<!DOCTYPE nmaprun>\n<?xml-stylesheet href="file:///usr/bin/../share/nmap/nmap.xsl" type="text/xsl"?>\n<!-- Nmap 7.94SVN scan initiated Sat Nov  7 10:00:00 2026 as: nmap -sV -sC -oX real.xml 127.0.0.1 -->\n<nmaprun scanner="nmap" args="nmap -sV -sC -oX real.xml 127.0.0.1" start="1794045600" startstr="Sat Nov  7 10:00:00 2026" version="7.94SVN" xmloutputversion="1.05">\n<scaninfo type="syn" protocol="tcp" numservices="1000" services="1-1000"/>\n<verbose level="0"/>\n<debugging level="0"/>\n'
TAIL = '<runstats><finished time="1794045610" timestr="Sat Nov  7 10:00:10 2026" summary="Nmap done at Sat Nov  7 10:00:10 2026; 1 IP address (1 host up) scanned in 10.00 seconds" elapsed="10.00" exit="success"/><hosts up="1" down="0" total="1"/></runstats>\n</nmaprun>\n'
HOST = '''<host starttime="1794045601" endtime="1794045609"><status state="up" reason="syn-ack" reason_ttl="64"/>
<address addr="127.0.0.1" addrtype="ipv4"/>
<hostnames><hostname name="localhost" type="user"/><hostname name="localhost" type="PTR"/></hostnames>
<ports><extraports state="closed" count="995"><extrareasons reason="conn-refused" count="995" proto="tcp" ports="1-21,23-79"/></extraports>
<port protocol="tcp" portid="22"><state state="open" reason="syn-ack" reason_ttl="64"/><service name="ssh" product="OpenSSH" version="9.6p1" extrainfo="protocol 2.0" ostype="Linux" method="probed" conf="10"><cpe>cpe:/a:openbsd:openssh:9.6p1</cpe></service>
<script id="ssh-hostkey" output="&#xa;  256 aa:bb:cc (ECDSA)&#xa;  256 dd:ee:ff (ED25519)"><table><elem key="bits">256</elem></table></script></port>
<port protocol="tcp" portid="80"><state state="open" reason="syn-ack" reason_ttl="64"/><service name="http" product="nginx" version="1.24.0" method="probed" conf="10"><cpe>cpe:/a:igor_sysoev:nginx:1.24.0</cpe></service>
<script id="http-title" output="Welcome to nginx!"><elem key="title">Welcome to nginx!</elem></script>
<script id="http-server-header" output="nginx/1.24.0"/></port>
<port protocol="tcp" portid="443"><state state="open" reason="syn-ack" reason_ttl="64"/><service name="http" product="nginx" tunnel="ssl" method="probed" conf="10"/></port>
<port protocol="tcp" portid="8000"><state state="open" reason="syn-ack"/><service name="http" product="SimpleHTTPServer" version="0.6" extrainfo="Python 3.11.2" method="probed" conf="10"/></port>
<port protocol="tcp" portid="8443"><state state="filtered" reason="no-response" reason_ttl="0"/><service name="https-alt" method="table" conf="3"/></port>
<port protocol="tcp" portid="9999"><state state="open" reason="syn-ack"/></port>
<port protocol="udp" portid="161"><state state="open|filtered" reason="no-response"/><service name="snmp" method="table" conf="3"/></port>
</ports>
<os><portused state="open" proto="tcp" portid="22"/><osmatch name="Linux 5.4" accuracy="100" line="1"><osclass type="general purpose" vendor="Linux" osfamily="Linux" osgen="5.X" accuracy="100"/></osmatch></os>
<uptime seconds="12345" lastboot="x"/>
<hostscript><script id="clock-skew" output="mean: 0s"/></hostscript>
<times srtt="50" rttvar="25" to="100000"/></host>
'''
w("real.xml", HEAD + HOST + TAIL)
w("real_v6.xml", HEAD + '<host><status state="up" reason="syn-ack"/><address addr="fe80::1%eth0" addrtype="ipv6"/><address addr="aa:bb:cc:dd:ee:ff" addrtype="mac" vendor="Acme"/><ports><port protocol="tcp" portid="80"><state state="open" reason="syn-ack"/><service name="http"/></port></ports></host>\n<host><status state="up" reason="syn-ack"/><address addr="2001:db8::1" addrtype="ipv6"/><hostnames><hostname name="v6.example.test" type="PTR"/></hostnames><ports><port protocol="tcp" portid="8080"><state state="open"/><service name="http-proxy"/></port></ports></host>\n' + TAIL)
w("down_only.xml", HEAD + '<host><status state="down" reason="no-response"/><address addr="192.0.2.99" addrtype="ipv4"/></host>\n' + TAIL.replace("1 host up","0 hosts up"))
w("no_hosts.xml", HEAD + TAIL)
w("trunc.xml", (HEAD + HOST)[:-200])
w("trunc2.xml", HEAD + HOST)  # no closing tag (scan interrupted, real nmap leaves this)
w("empty.xml", "")
w("notxml.txt", "hello world\n")
w("nmap_normal.nmap", "# Nmap 7.94 scan initiated\nNmap scan report for localhost (127.0.0.1)\nHost is up (0.00010s latency).\nPORT   STATE SERVICE\n22/tcp open  ssh\n\nNmap done: 1 IP address (1 host up) scanned in 0.10 seconds\n")
w("utf16.xml", (HEAD + HOST + TAIL).replace('UTF-8','UTF-16'), "w")
open(D+"/utf16.xml","wb").write(b"\xff\xfe" + (HEAD + HOST + TAIL).encode("utf-16-le"))
w("badport.xml", HEAD + HOST.replace('portid="22"','portid="99999"').replace('portid="80"', 'portid="abc"') + TAIL)
w("noaddr.xml", HEAD + '<host><status state="up"/><ports><port protocol="tcp" portid="80"><state state="open"/></port></ports></host>' + TAIL)
w("badaddr.xml", HEAD + '<host><status state="up"/><address addr="not an ip" addrtype="ipv4"/><ports><port protocol="tcp" portid="80"><state state="open"/></port></ports></host>' + TAIL)
w("noservice.xml", HEAD + '<host><status state="up"/><address addr="127.0.0.1" addrtype="ipv4"/><ports><port protocol="tcp" portid="80"><state state="open"/></port></ports></host>' + TAIL)
w("noports.xml", HEAD + '<host><status state="up"/><address addr="127.0.0.1" addrtype="ipv4"/></host>' + TAIL)
w("hostile.xml", HEAD + '<host><status state="up"/><address addr="127.0.0.1" addrtype="ipv4"/><hostnames><hostname name="a‮b.example" type="user"/></hostnames><ports><port protocol="tcp" portid="80"><state state="open"/><service name="http" product="\x1b]0;pwn\x07evil" version="‮1"/><script id="x" output="\x1b[2Jboom"/></port></ports></host>' + TAIL.replace("\x1b",""))
w("xxe.xml", '<?xml version="1.0"?><!DOCTYPE nmaprun [<!ENTITY a SYSTEM "file:///etc/passwd">]><nmaprun><host><status state="up"/><address addr="127.0.0.1" addrtype="ipv4"/><hostnames><hostname name="&a;"/></hostnames></host></nmaprun>')
# dup of hosts on many
hs = "".join('<host><status state="up"/><address addr="10.%d.%d.%d" addrtype="ipv4"/><ports><port protocol="tcp" portid="80"><state state="open"/><service name="http"/></port></ports></host>\n' % (i//65536%256, i//256%256, i%256) for i in range(5000))
w("many.xml", HEAD + hs + TAIL)
# huge: ~60MB of script output
big = HEAD + HOST.replace('output="Welcome to nginx!"', 'output="%s"' % ("A"*(60*1024*1024))) + TAIL
w("huge.xml", big)
w("scan.gnmap", "# Nmap 7.94 scan initiated Sat Nov  7 10:00:00 2026 as: nmap -sV -oG - 127.0.0.1\nHost: 127.0.0.1 (localhost)\tStatus: Up\nHost: 127.0.0.1 (localhost)\tPorts: 22/open/tcp//ssh//OpenSSH 9.6p1 (protocol 2.0)/, 80/open/tcp//http//nginx 1.24.0/, 443/open/tcp//ssl|http//nginx/, 8443/filtered/tcp//https-alt///, 25/closed/tcp//smtp///\tIgnored State: closed (995)\tOS: Linux\n# Nmap done at Sat Nov  7 10:00:10 2026 -- 1 IP address (1 host up) scanned in 10.00 seconds\n")
w("trunc.gnmap", "# Nmap 7.94 scan\nHost: 127.0.0.1 (localhost)\tPorts: 22/open/tcp//ssh//OpenS")
w("v6.gnmap", "Host: 2001:db8::1 ()\tPorts: 80/open/tcp//http///\n")
w("nofile_dir", "") ; os.remove(D+"/nofile_dir"); os.makedirs(D+"/adir", exist_ok=True)
