#!/usr/bin/env python3
"""EG4: Canary hits via the proxy against the echo origin (18910), forms, sweep, toggle/rename/delete, reopen.
usage: eg4_canary.py mine|ref classic|lens"""
import sys, os, re, base64, urllib.parse, binascii
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from eg4lib import *
which, shell = sys.argv[1], sys.argv[2]
port = {"mine": 19010, "ref": 19011}[which] + (10 if shell == "lens" else 0)
d = QA + "/canary-%s-%s" % (which, shell)
a = App(MINE if which == "mine" else REF, "eg4c%s%s" % (which, shell), port, d, shell=shell)
a.start(); a.walkthrough()
cls = shell == "classic"


def pal(q):
    a.key("C-S-p", t=0.8); a.text(q, t=0.8); a.key("Enter", t=1.2)


def canary():
    if cls:
        a.click(tabx(a, "Canary") + 1, 1, t=1)
    else:
        pal("go to canary")


def body(snap=None):
    s = a.screen()
    return s


canary()
a.snap("canary empty", rows=(0, 12))
a.key("n", t=1.0)
a.snap("after n", rows=(0, 12))
a.key("Enter", t=1.2)
s = a.screen()
m = re.search(r"cnry_[0-9A-Za-z]+", s)
tok = m.group(0) if m else None
print("token", tok)
if not tok:
    print(s); sys.exit(1)
a.snap("created", rows=(0, 14))
# send hits in several forms through the proxy to the echo server (reflects param c)
forms = {
    "raw": tok,
    "urlall": "".join("%%%02x" % ord(c) for c in tok),
    "b64": base64.b64encode(tok.encode()).decode(),
    "hex": binascii.hexlify(tok.encode()).decode(),
    "double": urllib.parse.quote("".join("%%%02x" % ord(c) for c in tok)),
}
for k, v in forms.items():
    print(k, proxy_get(port, "http://127.0.0.1:18910/?c=" + urllib.parse.quote(v, safe="%+=/_"))[:40])
for i in range(5):
    proxy_get(port, "http://127.0.0.1:18910/?c=" + tok + "&n=%d" % i)
time.sleep(2)
a.snap("hits after 10 requests", rows=(0, 30))
# tab to the hits table
a.key("Tab", t=0.6); a.key("Tab", t=0.6)
a.snap("hits focus", rows=(0, 30))
a.key("Enter", t=1.0); a.snap("hit opened", rows=(0, 40)); a.key("Escape", t=0.5)
# back to list; add a chain form (sweep)
for _ in range(3):
    if "Canaries" in a.screen().splitlines()[1 if cls else 0] and "▸ Canaries" in a.screen():
        break
    a.key("BTab", t=0.4)
a.key("Tab", t=0.5)
a.snap("forms strip focus", rows=(0, 8))
a.key("a", t=0.8); a.snap("add chain prompt", rows=(0, 20))
a.text("base64", t=0.4); a.key("Enter", t=1.5)
a.snap("after add chain", rows=(0, 30))
# lifecycle on list
for _ in range(3):
    a.key("BTab", t=0.4)
a.key("space", t=0.8); a.snap("deactivated", rows=(0, 12))
proxy_get(port, "http://127.0.0.1:18910/?c=" + tok + "&inactive=1"); time.sleep(1)
a.snap("hits while inactive", rows=(0, 30))
a.key("space", t=1.5); a.snap("reactivated", rows=(0, 30))
a.key("F2", t=0.8); a.key("C-a", t=0.2); a.text("renamed", t=0.3); a.key("Enter", t=1.0); a.snap("renamed", rows=(0, 12))
print("before reopen")
a.dump()
# quit and reopen
a.key("C-q", t=0.5); a.key("Enter", t=2.0)
a.out = []
a.start(wait=3.5); a.walkthrough()
canary(); time.sleep(1.5)
a.snap("reopened", rows=(0, 30))
a.key("Delete", t=0.8); a.snap("delete prompt", rows=(0, 30)); a.key("y", t=1.0); a.key("Enter", t=1.0)
a.snap("after delete", rows=(0, 30))
a.dump(d + "/out2.txt")
t1 = time.time(); a.key("C-q", t=0.4); a.key("Enter", t=0.0)
while a.alive() and time.time() - t1 < 15:
    time.sleep(0.05)
print("quit took", round(time.time() - t1, 2))
