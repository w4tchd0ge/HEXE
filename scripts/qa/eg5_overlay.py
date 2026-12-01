#!/usr/bin/env python3
"""EG5 P5: plant tags + notes (hostile text) in a closed project's overlay rows.
usage: eg5_overlay.py <project dir>"""
import sqlite3, json, sys, os

db = os.path.join(sys.argv[1], "history.sqlite")
c = sqlite3.connect(db)
note = json.dumps({"text": "SECRETNOTE-QA first line\nsecond \x1b[2J line‮evil\nthird\nfourth"})
rows = [
    ("host:ip:127.0.0.1", "note", 1, note),
    ("host:ip:127.0.0.1", "tags", 1, json.dumps({"tags": ["prod", "login-flow", "x\x1bbad"]})),
    ("endpoint:ip:127.0.0.1/tcp/18901/GET /other", "note", 1, json.dumps({"text": "SECRETNOTE-EP"})),
]
for r in rows:
    c.execute("insert or replace into graph_components values (?,?,?,?)", r)
c.commit()
print(c.execute("select entity_key, component from graph_components").fetchall())
