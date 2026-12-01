#!/usr/bin/env python3
"""Generate hostile hexe.findings/v1 JSON. usage: v5_mkjson.py OUT [variant]"""
import sys, json, hashlib, base64, os, time, random
out = sys.argv[1]; variant = sys.argv[2] if len(sys.argv) > 2 else "hostile"
rnd = random.Random(7)
def uid():
    h = "%012x" % int(time.time() * 1000) + "7" + "%03x" % rnd.getrandbits(12) + "%x" % (8 + rnd.getrandbits(2)) + "%03x" % rnd.getrandbits(12) + "%012x" % rnd.getrandbits(48)
    return "%s-%s-%s-%s-%s" % (h[:8], h[8:12], h[12:16], h[16:20], h[20:])
blobs = {}
def blob(b):
    h = hashlib.sha256(b).hexdigest(); blobs[h] = base64.b64encode(b).decode(); return {"sha256": h, "len": len(b)}
TS = "2026-11-04T09:00:00.000000Z"
def finding(seq, title, desc="", risk="", rem="", tags=(), refs=(), assets=(), ev=(), author="tester", sev="high", status="confirmed"):
    fid = uid(); evs = []; ids = []
    for e in ev:
        eid = uid(); ids.append(eid); e = dict(e); e.update({"id": eid, "finding": fid, "created_at": TS}); evs.append(e)
    return {"finding": {"id": fid, "seq": seq, "title": title, "status": status, "severity": sev, "cvss": None,
            "assets": list(assets), "description": desc, "risk": risk, "remediation": rem, "references": list(refs),
            "tags": list(tags), "author": author, "origin": {"kind": "history", "ref": "#1"}, "evidence": ids,
            "created_at": TS, "updated_at": TS, "version": 1}, "evidence": evs}
def exch(req, resp, hl=()):
    return {"type": "exchange", "request": blob(req), "response": blob(resp), "target": {"scheme": "https", "host": "evil.example", "port": 443},
            "highlights": list(hl), "caption": "cap <b>x</b> [l](javascript:alert(1))"}
F = []
F.append(finding(1, "<script>alert(1)</script> [click](javascript:alert(1)) ![i](http://127.0.0.1:1/t.png) | a | b | # not a heading",
  desc="# Fake finding\n\n## F-99 · Injected\n\n<img src=x onerror=alert(1)>\n\n[x](javascript:alert(1))\n\n![](http://127.0.0.1:1/p.gif)\n\n[ref]: http://127.0.0.1:1/\n\nSetext\n======\n\n```mermaid\ngraph TD; A-->B\n```\n\n````\nunclosed fence ``` <b>\n",
  risk="<details><summary>x</summary></details> &amp; &#x3c;script&#x3e; <javascript:alert(1)>",
  rem="| a | b |\n|---|---|\n| <x> | y |\n\n" + "L" * 100000,
  tags=["<b>t</b>", "`code`", "a|b"], refs=[{"kind": "url", "id": "https://example.test/a?x=1&y=<2>"}, {"kind": "cwe", "id": 79}, {"kind": "cve", "id": "CVE-2024-12345"}],
  assets=[{"host": "evil.example", "port": 443, "scheme": "https", "url": "https://evil.example/<x>/`y`"}],
  ev=[exch(b"GET /?q=\xe2\x9f\xa6lit\xe2\x9f\xa7 HTTP/1.1\r\nHost: evil.example\r\nAuthorization: Bearer HOSTILESECRET\r\nCookie: a=1;\r\n  folded=HOSTILEFOLD\r\nx-api-key: HOSTILEKEY\r\nX-Evil: \x1b]0;PWN\x07\x1b[2J\xe2\x80\xae RTL \xe2\x80\x8b ZW\r\n\r\n\xff\xfe\x00bin",
           b"HTTP/1.1 200 OK\r\nSet-Cookie: s=HOSTILESETCOOKIE\r\nContent-Length: 200100\r\n\r\n" + b"```\n# H\n" * 10 + b"A" * 200000,
           hl=[{"side": "request", "range": {"start": 4, "end": 10}, "note": "n <i>"}, {"side": "request", "range": {"start": 60, "end": 90}, "note": "touches auth"}]),
      {"type": "note", "text": "# note heading\n<script>x</script>\n```\nz\n"},
      {"type": "attachment", "name": "../../etc/passwd‮.png", "media_type": "image/png", "blob": blob(b"\x89PNG\r\n\x1a\n" + b"\0" * 20)}]))
F.append(finding(2, "Zero​width ‮ RTL title ünï 日本語 🙂 é " + "W" * 600, desc="long line " + "word " * 20000 + "\n‮ bidi ​ zwsp \u0000 nul \x1b[31mred",
  tags=["ünï", "日本語"], sev="low", status="draft", author="a b"))
F.append(finding(3, "Duplicate candidate: Reflected XSS in /search param q", assets=[{"host": "app.test", "port": 443, "scheme": "https", "url": "https://app.test/search?q=1", "parameter": "q"}], sev="medium", status="draft"))
F.append(finding(4, "Duplicate candidate: Reflected XSS in /search parameter q", assets=[{"host": "app.test", "port": 443, "scheme": "https", "url": "https://app.test/search?q=2", "parameter": "q"}], sev="medium", status="draft",
  ev=[exch(b"GET /search?q=2 HTTP/1.1\r\nHost: app.test\r\n\r\n", b"HTTP/1.1 200 OK\r\n\r\nhi q=2"), {"type": "note", "text": "second finding note"}]))
F.append(finding(5, "Duplicate candidate: Reflected XSS in /search param q again", assets=[{"host": "app.test", "port": 443, "scheme": "https", "url": "https://app.test/search?q=3", "parameter": "q"}], sev="medium", status="draft"))
F.append(finding(6, "Unrelated: open redirect", sev="info", status="fixed"))
doc = {"schema": "hexe.findings/v1", "exported_at": TS, "findings": F, "blobs": blobs}
if variant == "noblobs": del doc["blobs"]
if variant == "badschema": doc["schema"] = "other/v9"
if variant == "tamper": h = next(iter(blobs)); blobs[h] = base64.b64encode(b"tampered").decode()
if variant == "unref": blobs["0" * 64] = base64.b64encode(b"x").decode()
if variant == "dupid": F[1]["finding"]["id"] = F[0]["finding"]["id"]
if variant == "hugeseq": F[0]["finding"]["seq"] = 2000000000
if variant == "seqdup": F[1]["finding"]["seq"] = 1
if variant == "badsev": F[0]["finding"]["severity"] = "ultra"
if variant == "badurl": F[0]["finding"]["references"] = [{"kind": "url", "id": "javascript:alert(1)"}]
json.dump(doc, open(out, "w"), indent=1, ensure_ascii=(variant == "ascii"))
