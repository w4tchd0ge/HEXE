import os, sys, shutil, json, time
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v5lib.py")).read())
F = QA + "/../files/"
shutil.rmtree(HOME, ignore_errors=True); os.makedirs(HOME); fresh()
d = json.load(open(F + "hostile.json"))
for i, t in enumerate(["../../../etc/passwd", "日本語", "..", "CON", "a/b\\c:d*e?", ".hidden", "  ", "-rf"]):
    d["findings"][i % 6]["finding"]["title"] = t if i < 6 else d["findings"][i % 6]["finding"]["title"]
d["findings"][0]["finding"]["title"] = "../../../etc/passwd"
d["findings"][1]["finding"]["title"] = "日本語"
d["findings"][2]["finding"]["title"] = ".."
d["findings"][3]["finding"]["title"] = "a/b\\c:d*e?"
d["findings"][4]["finding"]["title"] = ".hidden"
d["findings"][5]["finding"]["title"] = "-rf --help"
json.dump(d, open(F + "names.json", "w"))
s = mk(30, 100, env=dict(NOTOOLS)); go_findings(s)
do_import(s, F + "names.json"); print(status(s).strip()[-40:])
do_export(s, fmt=1, path="~/names"); print(status(s).strip()[-60:])
print(sorted(os.listdir(HOME + "/names")))
print(sorted(os.listdir(HOME)))
print(open(HOME + "/names/index.md").read()[:1500])
s.kill()
