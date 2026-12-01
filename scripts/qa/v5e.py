import os, sys, shutil, json
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v5lib.py")).read())
F = QA + "/../files/"
shutil.rmtree(HOME, ignore_errors=True); os.makedirs(HOME)
fresh()
s = mk(40, 120, env=dict(NOTOOLS))
go_findings(s)
do_import(s, F + "hostile.json"); print("import:", status(s))
# collision refusal
do_import(s, F + "hostile.json"); show(s, "collision", (5, 20)); s.send(ESC, .3); s.send(ESC, .3)
print("after collision:", [l for l in s.sc.lines() if "Findings ·" in l][:1])
# Markdown default (redacted)
do_export(s); print("md:", status(s))
t = open(HOME + "/hexe-findings.md").read()
print(len(t), mode(HOME + "/hexe-findings.md"))
for sec in ("HOSTILESECRET", "HOSTILEFOLD", "HOSTILEKEY", "HOSTILESETCOOKIE"): print(sec, sec in t)
open(QA + "/../md_hostile.md", "w").write(t)
# markdown folder
do_export(s, fmt=1); print("folder:", status(s))
d = HOME + "/hexe-findings"
for p in hexe_files(d): print(p[len(HOME):], mode(p), os.path.getsize(p))
print("dir mode", mode(d))
# folder again -> Replace files confirm
do_export(s, fmt=1); show(s, "folder replace", (12, 30)); s.send(b"y", 1.0); print(status(s)); s.send(ESC, .3)
# json evidence off
do_export(s, fmt=2, evidence=False, path="~/noev.json", enter=False); show(s, "json noev", (12, 32))
s.send(b"\r", 1.0); print(status(s))
# import noev into same -> collision or noev?
do_import(s, "~/noev.json"); show(s, "noev import", (10, 24))
s.send(ESC, .3); s.send(ESC, .3)
# JSON default, Selected, status chips
do_export(s, fmt=2, path="~/all.json"); print("json:", status(s)); print(mode(HOME + "/all.json"))
do_export(s, fmt=2, scope=2, path="~/sel.json"); print("sel:", status(s))
do_export(s, fmt=2, status_toggle=(2,), path="~/fp.json"); print("fp chip:", status(s))
j = json.load(open(HOME + "/fp.json")); print("fp count", len(j["findings"]))
j = json.load(open(HOME + "/all.json")); print("all count", len(j["findings"]))
print("alive", s.alive())
s.kill()
