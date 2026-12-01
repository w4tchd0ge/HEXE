"""L9 (Scan with nmap...) QA helpers. Fake nmap only (PATH is J/bin). 127.0.0.1 / documentation addresses only."""
import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "s5lib.py")).read())

FAKE_NMAP = r'''#!/bin/sh
D="$(dirname "$0")/.."
if [ "$1" = "--version" ]; then echo "Nmap version 7.94 ( fake )"; exit 0; fi
echo "$*" >> "$D/argv.log"
case "$*" in *-sU*)
  if [ -f "$D/noroot" ]; then echo "You requested a scan type which requires root privileges." >&2; echo "QUITTING!" >&2; exit 1; fi;;
esac
cat <<XML
<?xml version="1.0"?>
<nmaprun scanner="nmap" args="nmap $*" start="1793527200" version="7.94" xmloutputversion="1.05">
<host><status state="up" reason="user-set"/><address addr="127.0.0.1" addrtype="ipv4"/><hostnames><hostname name="localhost" type="user"/></hostnames><ports>
<port protocol="tcp" portid="22"><state state="open" reason="syn-ack"/><service name="ssh" product="OpenSSH" version="9.2" method="probed" conf="10"/></port>
<port protocol="tcp" portid="8080"><state state="open" reason="syn-ack"/><service name="http" product="py" method="probed" conf="10"/></port>
</ports></host>
</nmaprun>
XML
exit 0
'''


def l9boot(rows=24, cols=80, scope='[[include]]\nhost = "127.0.0.1"\n', cfg_extra="", env=None, fake=True):
    h = s5boot(rows, cols, scope=scope, cfg_extra=cfg_extra, env=env)
    if fake:
        p = J + "/bin/nmap"
        open(p, "w").write(FAKE_NMAP)
        os.chmod(p, 0o755)
        for t in ("cat", "dirname", "sleep"):
            if not os.path.exists(J + "/bin/" + t):
                os.symlink("/usr/bin/" + t, J + "/bin/" + t)
    r = subprocess.run(["/bin/sh", "-c", "command -v nmap"], env={"PATH": J + "/bin"}, capture_output=True, text=True)
    assert r.stdout.strip() in ("", J + "/bin/nmap"), r.stdout
    return h


def argv():
    try:
        return open(J + "/argv.log").read()
    except FileNotFoundError:
        return ""
