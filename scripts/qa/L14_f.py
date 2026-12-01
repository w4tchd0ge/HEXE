exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L14_lib2.py")).read())
# Secret masking variants via file import (XML args=). Marker QAK<letter> must appear nowhere on screen or on disk.
from xml.sax.saxutils import escape, quoteattr
V = {
 "a": "nmap --script-args=pass=QAKa1,smbpass=QAKa2 -sV 127.0.0.1",
 "b": "nmap --script-args 'ftp-brute.timeout=5s,passwd=QAKb' 127.0.0.1",
 "c": "nmap --script-args 'creds.mysql=root:QAKc' 127.0.0.1",
 "d": "nmap --script-args smbhash=QAKd 127.0.0.1",
 "e": "nmap --script-args snmpcommunity=QAKe 127.0.0.1",
 "g": "nmap --script-args http.password=QAKg 127.0.0.1",
 "h": "nmap --script-args ldap.password=QAKh 127.0.0.1",
 "j": "nmap --script-args pass=\"QAKj word\" 127.0.0.1",
 "k": "nmap --script-args 'password={a=QAKk}' 127.0.0.1",
 "l": "nmap --script-args mssql.password=QAKl 127.0.0.1",
 "m": "nmap --script-args unsafe=1,smbpassword=QAKm 127.0.0.1",
 "n": "nmap --script-args 'user=root,pwd=QAKn' 127.0.0.1",
 "o": "nmap --script-args=\"pass=QAKo\" 127.0.0.1",
 "p": "nmap --script-args 'ssh.pass=QAKp' 127.0.0.1",
 "q": "nmap --script-args userdb=/u,passdb=/p,brute.credfile=QAKq 127.0.0.1",
 "r": "nmap --script-args 'http-aspnet-debug.path=/x,authpass=QAKr' 127.0.0.1",
 "s": "nmap --script-args 'wp-brute.pass=QAKs' 127.0.0.1",
 "t": "nmap --script-args 'mongodb.password=QAKt,redis.pass=QAKt2' 127.0.0.1",
 "u": "nmap --script-args-file /tmp/QAKu 127.0.0.1",
 "v": "nmap --script-args 'token=QAKv,apikey=QAKv2,api_key=QAKv3,auth=QAKv4' 127.0.0.1",
}
h = s5boot(rows, cols, scope=SCOPE)
to_services(h)
for i, (k, a) in enumerate(V.items()):
    os.makedirs(FX, exist_ok=True); p = "%s/v_%s.xml" % (FX, k)
    open(p, "w").write('<?xml version="1.0"?>\n<nmaprun scanner="nmap" args=%s start="1793527200" version="7.94" xmloutputversion="1.05">\n<host><status state="up"/><address addr="127.0.0.%d" addrtype="ipv4"/><ports><port protocol="tcp" portid="80"><state state="open"/><service name="http"/></port></ports></host></nmaprun>\n' % (quoteattr(a), i + 20))
    import_file(h, p); h.send(b"\x1b", .1)
h.pump(1)
leak = [k for k in V if ("QAK" + k) in h.text()]
print("ON SCREEN:", leak)
h.send(b"\x1b[B", .2); h.send(b"\x1b[D", .2)
for pg in range(6):
    h.send(b"\x1b[6~", .2)
    for k in V:
        if "QAK" + k in h.text(): print("ON SCREEN scrolled:", k)
show(h, 1, rows, "detail")
h.quit(); h.pump(1)
print(subprocess.run([sys.executable, os.path.join(os.path.dirname(os.path.abspath(__file__)), "L14_scan.py"), J, "QAK"], capture_output=True, text=True).stdout)
db = sqlite3.connect(J + "/data/projects/default/assets.sqlite") if False else None
