import os, sys, shutil, json, stat
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v5lib.py")).read())
F = QA + "/../files/"
shutil.rmtree(HOME, ignore_errors=True); os.makedirs(HOME)
fresh()
s = mk(30, 110, env=dict(NOTOOLS))
go_findings(s)
# empty project export
do_export(s); print("empty project export:", status(s).strip()[-80:]); show(s, "", (8, 24)) if "Export findings" in s.text() else None
s.send(ESC, .3)
if "Export findings" in s.text(): s.send(ESC, .3)
do_import(s, F + "hostile.json"); print(status(s).strip()[-50:])
do_export(s, fmt=2, path="~/rt1.json"); print("rt1:", status(s).strip()[-60:])
# fresh project
s.kill()
fresh()
s = mk(30, 110, env=dict(NOTOOLS)); go_findings(s)
do_import(s, "~/rt1.json"); print("rt import:", status(s).strip()[-60:])
do_export(s, fmt=2, path="~/rt2.json"); print("rt2:", status(s).strip()[-60:])
a = json.load(open(HOME + "/rt1.json")); b = json.load(open(HOME + "/rt2.json"))
a.pop("exported_at"); b.pop("exported_at")
print("ROUNDTRIP EQUAL:", a == b)
if a != b:
    for k in a:
        if a[k] != b.get(k): print("differs:", k)
# import again -> collision, no change
do_import(s, "~/rt1.json"); print("again:", [l for l in s.sc.lines() if "Not imported" in l])
s.send(ESC, .3); s.send(ESC, .3)
# hugeseq + seqdup variants into this project
do_import(s, F + "hugeseq.json"); print("hugeseq:", status(s).strip()[-60:], [l for l in s.sc.lines() if "Not imported" in l])
s.send(ESC, .3)
do_import(s, F + "seqdup.json"); print("seqdup:", status(s).strip()[-60:], [l for l in s.sc.lines() if "Not imported" in l])
s.send(ESC, .3)
show(s, "list", (2, 24))
# new finding after import: number
s.send(b"n", .6); s.send(b"\r", .3); print(status(s).strip()[-60:])
show(s, "after new", (2, 12))
# Filter set then export (Filtered default)
s.send(ESC, .3)
s.send(b"/", .3); s.send(b"XSS", .3); s.send(b"\r", .5)
pal(s, "Export findings"); show(s, "export with filter", (8, 24)); s.send(b"\r", 1.0); print(status(s).strip()[-80:])
print("alive", s.alive()); s.kill()
