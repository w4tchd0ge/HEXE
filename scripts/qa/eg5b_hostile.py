#!/usr/bin/env python3
"""EG5 re-check, UX §10 item 4 / QA-EG5-3/-4 / item 13: hostile world text.
Phase 1 (this script): fresh lens project, canary with a hostile label, nmap import whose PTR name
carries bidi + zero-width, traffic to 127.0.0.2:18902 (hostile Server header from eg5_origin.py)
carrying the canary token; quit; plant hostile tags + note on host:ip:127.0.0.2; restart with the
Apprentice config so eg5_mcp.py can call get_entity. Leaves the session running (sock `bh`).
usage: EG5_QA=qa-eg5b eg5b_hostile.py"""
import os, sys, sqlite3, json
os.environ.setdefault("EG5_QA", "qa-eg5b")
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from eg5lib import *  # noqa

TOKEN = "cnry_QaHostile7x"
a = App(MINE, "bh", 19611, QA + "/hostile", shell="lens", cols=160, rows=45)
a.start(); a.walkthrough()
a.key("C-q"); a.key("Enter", t=2.0); a.kill()
with open(os.path.join(a.project, "canary.toml"), "w") as f:
    f.write('[[canary]]\nid = "%s"\nlabel = "probe\\u001b[2J\\u202eevil\\u200b"\nactive = true\nmatch = ["defaults"]\n' % TOKEN)
scan = nmap_xml(os.path.join(QA, "scanH.xml"), [
    ("127.0.0.2", [("ev‮il​.test", "PTR")], [(18902, "http", "nginx", "1.24.0")]),
])
a.start(); a.walkthrough()
a.goto("m")
a.import_scan(scan)
for p in ("/", "/a?id=%s" % TOKEN, "/b", "/a"):
    req(a.port, "GET", "http://127.0.0.2:18902" + p)
time.sleep(2)
a.key("C-q"); a.key("Enter", t=2.0); a.kill()
c = sqlite3.connect(os.path.join(a.project, "history.sqlite"))
note = json.dumps({"text": "SECRETNOTE-QA first\nsecond \x1b[2J line‮evil​z\nthird"})
for r in [("host:ip:127.0.0.2", "note", 1, note),
          ("host:ip:127.0.0.2", "tags", 1, json.dumps({"tags": ["prod", "x\x1bbad", "r‮tl", "zw​sp"]}))]:
    c.execute("insert or replace into graph_components values (?,?,?,?)", r)
c.commit(); c.close()
print(a.d)
