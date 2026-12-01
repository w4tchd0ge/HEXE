#!/usr/bin/env python3
"""Make oversized / pathological import files in DIR (argv[1]); needs hostile.json there."""
import json, base64, hashlib, os, sys
d = sys.argv[1]
with open(d + "/junk270.json", "w") as f:
    f.write('{"schema":"hexe.findings/v1","pad":"')
    chunk = "A" * (1 << 20)
    for _ in range(270): f.write(chunk)
    f.write('","findings":[]}')
open(d + "/deep.json", "w").write("[" * 2000000)
open(d + "/deep2.json", "w").write('{"schema":"hexe.findings/v1","findings":' + "[" * 100000 + "]" * 100000 + "}")
doc = json.load(open(d + "/hostile.json"))
body = b"HTTP/1.1 200 OK\r\nContent-Length: 31457000\r\n\r\n" + bytes(range(256)) * ((31457280 - 200) // 256)
h = hashlib.sha256(body).hexdigest()
doc["blobs"][h] = base64.b64encode(body).decode()
ev = doc["findings"][5]
f = ev["finding"]; eid = "01a1a5de-6dfb-746b-b257-d2e169039b99"
f["evidence"].append(eid)
ev["evidence"].append({"id": eid, "finding": f["id"], "type": "exchange", "request": doc["findings"][3]["evidence"][0]["request"],
    "response": {"sha256": h, "len": len(body)}, "target": {"scheme": "https", "host": "big.example", "port": 443},
    "highlights": [], "created_at": "2026-11-04T09:00:00.000000Z"})
json.dump(doc, open(d + "/big50.json", "w"))
# trailing garbage and BOM variants
txt = open(d + "/hostile.json").read()
open(d + "/trailing.json", "w").write(txt + "\n{}")
open(d + "/bom.json", "w", encoding="utf-8-sig").write(txt)
