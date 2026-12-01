"""EG5 QA harness: reuses eg2lib/eg4lib with a private scratch dir and nmap XML fixtures."""
import os, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from eg4lib import *  # noqa: F401,F403
from eg2lib import REPO, sh

QA = os.path.join(REPO, "target", os.environ.get("EG5_QA", "qa-eg5"))
os.makedirs(QA, exist_ok=True)


def nmap_xml(path, hosts):
    """hosts: list of (addr, [(name, type)], [(port, service, product, version)])"""
    out = ['<?xml version="1.0"?>',
           '<nmaprun scanner="nmap" args="nmap -sV 127.0.0.1" start="1793527200" version="7.94" xmloutputversion="1.05">']
    for addr, names, ports in hosts:
        out.append('<host><status state="up"/><address addr="%s" addrtype="ipv4"/><hostnames>' % addr)
        for n, t in names:
            out.append('<hostname name="%s" type="%s"/>' % (n, t))
        out.append('</hostnames><ports>')
        for p, svc, prod, ver in ports:
            out.append('<port protocol="tcp" portid="%d"><state state="open"/><service name="%s" product="%s" version="%s"/></port>' % (p, svc, prod, ver))
        out.append('</ports></host>')
    out.append('</nmaprun>')
    open(path, "w").write("\n".join(out) + "\n")
    return path


SCAN_A = nmap_xml(os.path.join(QA, "scanA.xml"), [
    ("127.0.0.1", [("localhost", "PTR")], [(22, "ssh", "OpenSSH", "9.7p1"), (18901, "http", "nginx", "1.24.0")]),
])
SCAN_B = nmap_xml(os.path.join(QA, "scanB.xml"), [
    ("127.0.0.1", [("localhost", "PTR")], [(22, "ssh", "OpenSSH", "9.7p1"), (8080, "http", "Jetty", "11"), (18901, "http", "nginx", "1.24.0")]),
])


def req(port, method, url, body=None, hdr=()):
    a = ["curl", "-s", "-m", "10", "-x", "http://127.0.0.1:%d" % port, "-X", method, url]
    if body is not None:
        a += ["--data-binary", body]
    for h in hdr:
        a += ["-H", h]
    return sh(*a).stdout


def raw_proxy(port, data):
    """Send raw bytes to the proxy listener; return the response head."""
    import socket
    s = socket.create_connection(("127.0.0.1", port), timeout=10)
    s.sendall(data)
    s.settimeout(5)
    r = b""
    try:
        while True:
            c = s.recv(65536)
            if not c:
                break
            r += c
            if b"\r\n\r\n" in r:
                break
    except Exception:
        pass
    s.close()
    return r


def find(a, needle, screen=None):
    """(x, y) 1-based of the first occurrence on screen, or None."""
    for y, line in enumerate((screen or a.screen()).splitlines()):
        i = line.find(needle)
        if i >= 0:
            return i + 1, y + 1
    return None


def classic_import(a, path):
    """Classic shell: Target tab, Services view, import dialog."""
    p = find(a, " Target ")
    a.click(p[0] + 1, p[1], t=0.8)
    p = find(a, "Services")
    a.click(p[0] + 1, p[1], t=0.8)
    a.import_scan(path)
