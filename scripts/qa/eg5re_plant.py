#!/usr/bin/env python3
"""EG5b re-check: plant / dump overlay rows in a stopped project.
usage: eg5re_plant.py <project dir> over|frozen|dump|schema99|schema1
  over:   300 valid tags + a 20 011-byte note on host:ip:127.0.0.1 (over the 256 / 16 KiB caps)
  frozen: host tags at version 99 (newer), host note invalid JSON, service 18901 tags invalid JSON
  dump:   print every graph_components row (sha256 of the value) for a before/after compare"""
import hashlib, json, os, sqlite3, sys

c = sqlite3.connect(os.path.join(sys.argv[1], "history.sqlite"))
mode = sys.argv[2]
H, S = "host:ip:127.0.0.1", "port:ip:127.0.0.1/tcp/18901"
if mode == "over":
    c.execute("insert or replace into graph_components values (?,?,?,?)",
              (H, "tags", 1, json.dumps({"tags": ["t%03d" % i for i in range(300)]})))
    c.execute("insert or replace into graph_components values (?,?,?,?)",
              (H, "note", 1, json.dumps({"text": "HEAD " + "n" * 20006})))
elif mode == "frozen":
    c.execute("insert or replace into graph_components values (?,?,?,?)",
              (H, "tags", 99, json.dumps({"tags": ["future"], "extra": 1})))
    c.execute("insert or replace into graph_components values (?,?,?,?)", (H, "note", 1, "not json"))
    c.execute("insert or replace into graph_components values (?,?,?,?)", (S, "tags", 1, "{broken"))
elif mode in ("schema99", "schema1"):
    c.execute("update subsystem_schema set version=? where name='graph'", (99 if mode == "schema99" else 1,))
elif mode == "dump":
    for k, comp, v, val in c.execute("select * from graph_components order by 1,2"):
        print(k, comp, v, len(val), hashlib.sha256(val.encode("utf-8", "surrogatepass")).hexdigest()[:16],
              val[:60].replace("\n", " "))
c.commit()
c.close()
