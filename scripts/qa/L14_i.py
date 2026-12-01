exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L14_lib2.py")).read())
import json, base64
# Findings import errors. usage: COLS= ROWS= python3 L14_i.py
mkfx()
def finding(**kw):
    f = {"id": "0192f3c4-0000-7000-8000-000000000001", "seq": 1, "title": "T", "status": "draft", "severity": "high", "assets": [], "description": "d", "risk": "", "remediation": "", "references": [], "tags": [], "author": "t", "origin": {"kind": "history", "ref": "#1"}, "evidence": [], "created_at": "2026-11-01T12:00:00Z", "updated_at": "2026-11-01T12:00:00Z", "version": 1}
    f.update(kw); return f
def doc(**kw):
    f = finding(**kw.pop("f", {}))
    d = {"schema": "hexe.findings/v1", "exported_at": "2026-11-04T10:00:00Z", "findings": [{"finding": f, "evidence": []}], "blobs": {}}
    d.update(kw); return d
W = lambda n, b: open(FX + n, "wb").write(b if isinstance(b, bytes) else b.encode())
good = json.dumps(doc(), indent=2)
W("f_good.json", good)
W("f_bom.json", b"\xef\xbb\xbf" + good.encode())
W("f_sev.json", json.dumps(doc(f={"severity": "ultra"}), indent=2))
W("f_status.json", json.dumps(doc(f={"status": "open"}), indent=2))
W("f_origin.json", json.dumps(doc(f={"origin": {"kind": "weird"}}), indent=2))
W("f_title.json", json.dumps(doc(f={"title": None}), indent=2))
W("f_missing.json", json.dumps({**doc(), "findings": [{"finding": {k: v for k, v in finding().items() if k != "title"}, "evidence": []}]}, indent=2))
W("f_schema.json", json.dumps(doc(schema="other/v9"), indent=2))
W("f_trail.json", good + "\n{}")
W("f_seq.json", json.dumps(doc(f={"seq": "one"}), indent=2))
W("f_ver.json", json.dumps(doc(f={"version": -1}), indent=2))
W("f_ref.json", json.dumps(doc(f={"references": [{"kind": "cwe", "id": "x"}]}), indent=2))
# big: ~12 MiB of blobs then an invalid severity in finding 2
import hashlib
blobs = {}
for i in range(12):
    b = os.urandom(1024 * 1024); blobs[hashlib.sha256(b).hexdigest()] = base64.b64encode(b).decode()
big = doc(); big["blobs"] = blobs
big["findings"].append({"finding": finding(id="0192f3c4-0000-7000-8000-000000000002", seq=2, severity="ultra"), "evidence": []})
W("f_big.json", json.dumps(big))
W("f_bigok.json", json.dumps({**doc(), "blobs": blobs}))
h = s5boot(rows, cols, scope=SCOPE)
h.goto("Findings")
def imp(name):
    h.send(b"\x10", .4); h.send(b"Import findings", .4); h.send(ENTER, .6)
    h.paste((FX + name if not name.startswith("/") else name).encode(), .3); h.send(ENTER, 1.5); h.pump(float(os.environ.get("WAIT", "0")))
    print("=====", name); show(h, 1, rows, name)
    h.send(b"\x1b", .3); h.send(b"\x1b", .3)
for n in sys.argv[1:] or ["f_good.json"]:
    imp(n)
h.quit()
