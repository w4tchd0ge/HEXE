import os, sys, shutil
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v5lib.py")).read())
rows, cols = int(sys.argv[1]), int(sys.argv[2])
F = QA + "/../files/"
shutil.rmtree(HOME, ignore_errors=True); os.makedirs(HOME)
fresh()
s = mk(rows, cols, env=dict(NOTOOLS))
go_findings(s)
def imp(path, label=None):
    pal(s, "Import findings")
    s.send(path.encode(), .3)
    s.send(b"\r", 1.5)
    L = s.sc.lines()
    print("-----", label or path[-30:])
    # dialog region: lines containing box chars in middle; print all non-empty lines between 3 and rows-1
    for i, l in enumerate(L[2:-1]):
        if "Import findings" in l or "Not imported" in l or "Imported" in l or "┃" in l and "│" in l:
            pass
    sh(s, label or path, None)
    return s.sc.text()
def esc(): s.send(b"\x1b", .4)
for v in ["badschema", "tamper", "unref", "dupid", "badsev", "badurl", "noblobs"]:
    imp(F + v + ".json", v); esc(); esc()
imp("/nonexistent/x.json", "nonexistent"); esc()
imp("/etc", "directory"); esc()
imp("/dev/zero", "dev-zero"); esc()
imp("/dev/null", "dev-null"); esc()
imp("~/nothere.json", "tilde missing"); esc()
imp("", "empty"); esc()
open(HOME + "/garbage.json", "wb").write(os.urandom(1000))
imp("~/garbage.json", "garbage"); esc()
open(HOME + "/trunc.json", "w").write(open(F + "hostile.json").read()[:100000])
imp("~/trunc.json", "truncated"); esc()
open(HOME + "/empty.json", "w").write("")
imp("~/empty.json", "empty-file"); esc()
open(HOME + "/utf16.json", "wb").write(open(F + "hostile.json").read().encode("utf-16"))
imp("~/utf16.json", "utf16"); esc()
os.symlink(F + "hostile.json", HOME + "/link.json")
imp("~/link.json", "symlink-to-good");
print("alive", s.alive())
s.kill()
