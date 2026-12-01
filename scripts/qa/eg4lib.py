"""EG4 QA harness: reuses eg2lib with a private scratch dir."""
import os, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import eg2lib
from eg2lib import *
QA = os.path.join(REPO, "target", "qa-eg4")
XML1 = os.path.join(eg2lib.QA, "scan1.xml")
XML2 = os.path.join(eg2lib.QA, "scan2.xml")

def tabx(a, name, row=0):
    line = a.screen().splitlines()[row] + " "
    i = line.find(" " + name + " ")
    return i + 2 if i >= 0 else None

def flood(port, n, T=8, hosts=None, extra=""):
    import threading, http.client
    hosts = hosts or ["localhost:18901", "127.0.0.2:18902", "127.0.0.4:18901", "127.0.0.1:18910"]
    def w(k):
        c = http.client.HTTPConnection("127.0.0.1", port, timeout=30)
        for i in range(k, n, T):
            h = hosts[i % len(hosts)]
            try:
                c.request("GET", "http://%s/p%d/x?id=%d&u=%d&c=q%d%s" % (h, i % 50, i, i % 97, i % 300, extra), headers={"Cookie": "sid=s%d; k%d=v" % (i, i % 40)})
                c.getresponse().read()
            except Exception:
                c = http.client.HTTPConnection("127.0.0.1", port, timeout=30)
    ts = [threading.Thread(target=w, args=(k,)) for k in range(T)]
    [t.start() for t in ts]
    return ts
