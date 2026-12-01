exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s5lib.py")).read())
cols = int(os.environ.get("COLS", "80")); rows = int(os.environ.get("ROWS", "24"))
if os.environ.get("SHORT"): J = os.environ["SHORT"]

FAKE = r'''#!/bin/bash
D=@D@
[ "$1" = "-V" ] && { echo "ffuf version 2.1.0"; exit 0; }
out=""; url=""
while [ $# -gt 0 ]; do case "$1" in -o) out="$2"; shift 2;; -u) url="$2"; shift 2;; *) shift;; esac; done
echo "START $$ $url" >> $D/runs.log
if [ -e $D/hold ]; then while [ -e $D/hold ]; do sleep 0.2; done; fi
if [ -e $D/noisy ]; then i=0; while [ $i -lt 20000 ]; do echo "line $i padding padding padding padding"; i=$((i+1)); done; fi
base="${url%FUZZ}"
printf '{"commandline":"x","results":[{"url":"%sadmin","status":200,"length":5},{"url":"%sx","status":200,"length":6}]}' "$base" "$base" > "$out"
echo "END $$ $url" >> $D/runs.log
'''


def fake():
    p = J + "/bin/ffuf"
    open(p, "w").write(FAKE.replace("@D@", J))
    os.chmod(p, 0o755)
    for t in ("sleep", "cat", "dirname", "env"):
        if not os.path.exists(J + "/bin/" + t) and os.path.exists("/usr/bin/" + t):
            os.symlink("/usr/bin/" + t, J + "/bin/" + t)


def runs():
    try:
        return open(J + "/runs.log").read().splitlines()
    except FileNotFoundError:
        return []


def boot(ports, oos_ports=(), **kw):
    h = s5boot(rows, cols, **kw)
    fake()
    extra = ""
    if oos_ports:
        extra = '<host><status state="up"/><address addr="127.0.0.2" addrtype="ipv4"/><ports>' + "".join('<port protocol="tcp" portid="%d"><state state="open"/><service name="http" method="probed" conf="10"/></port>' % p for p in oos_ports) + '</ports></host>'
    nmap_xml(J + "/scan.xml", [(p, "http", False) for p in ports] + [(ports[0] + 100, "ssh", False)], extra)
    to_services(h)
    import_file(h, J + "/scan.xml")
    return h


def palette(h, text):
    h.send(b"\x10", .2)
    h.wait("Command palette", 5)
    h.send(text.encode(), .4)
