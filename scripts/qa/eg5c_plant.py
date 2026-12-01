#!/usr/bin/env python3
"""EG5b real-app test: plant hostile tags and an over-cap note in a stopped project's overlay
(as a plugin or an imported project could write them): control/bidi/zero-width, upper case, a digit
start, 40 characters, 307 tags (over the 256 cap), a 20 KiB note (over 16 KiB) with ESC and bidi, and
one unreadable value. usage: eg5c_plant.py <project dir> [all|hostile|cap|bignote|smallnote]
  hostile: only the 7 rule-breaking tags; cap: 300 valid tags; bignote/smallnote: only the note."""
import json, os, sqlite3, sys

db = os.path.join(sys.argv[1], "history.sqlite")
mode = sys.argv[2] if len(sys.argv) > 2 else "all"
c = sqlite3.connect(db)
bad = ["prod", "x\x1bbad", "r‮tl", "zw​sp", "UPPER", "1digit", "a" * 40]
cap = ["t%03d" % i for i in range(300)]
tags = {"all": bad + cap, "hostile": bad, "cap": cap}.get(mode, ["prod"])
note = "HEAD ‮\x1b[31m" + "n" * (20000 if mode in ("all", "bignote") else 50)
rows = [
    ("host:ip:127.0.0.1", "tags", 1, json.dumps({"tags": tags})),
    ("host:ip:127.0.0.1", "note", 1, json.dumps({"text": note})),
    ("port:ip:127.0.0.1/tcp/18901", "tags", 1, "not json"),
]
for r in rows:
    c.execute("insert or replace into graph_components values (?,?,?,?)", r)
c.commit()
c.close()
print("planted", len(tags), "tags,", len(note), "byte note")
