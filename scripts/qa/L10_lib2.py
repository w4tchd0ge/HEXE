exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L10_lib.py")).read())


def host_xml(addr, ports, name="http"):
    return '<host><status state="up"/><address addr="%s" addrtype="ipv4"/><ports>' % addr + "".join('<port protocol="tcp" portid="%d"><state state="open"/><service name="%s" method="probed" conf="10"/></port>' % (p, name) for p in ports) + '</ports></host>\n'


def boot_hosts(hosts, scope, **kw):
    """hosts: {addr: [ports]}; scope: scope.toml text."""
    h = s5boot(rows, cols, scope=scope, **kw)
    fake()
    open(J + "/scan.xml", "w").write('<?xml version="1.0"?>\n<nmaprun scanner="nmap" args="nmap -sV x" start="1793527200" version="7.94" xmloutputversion="1.05">\n' + "".join(host_xml(a, p) for a, p in hosts.items()) + '</nmaprun>\n')
    to_services(h)
    import_file(h, J + "/scan.xml")
    return h


def alive():
    return int(subprocess.run("ps -eo pid,args | grep -c '[l]10/bin/ffuf'", shell=True, capture_output=True, text=True).stdout)
