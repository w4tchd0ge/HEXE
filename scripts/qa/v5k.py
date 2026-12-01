import os, sys, shutil, json, stat
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v5lib.py")).read())
F = QA + "/../files/"
shutil.rmtree(HOME, ignore_errors=True); os.makedirs(HOME)
fresh()
s = mk(30, 100, env=dict(NOTOOLS))
go_findings(s)
do_import(s, F + "hostile.json")
pal(s, "Export findings")
def rowtext(label):
    for l in s.sc.lines():
        if l.count("┃") >= 2 and label in l: return l.split("┃")[-2] if False else l[l.index(label):l.index(label) + 60].rstrip()
def clickin(label, pat, off=1):
    for y, l in enumerate(s.sc.lines()):
        if label in l:
            i = l.index(pat, l.index(label));
            # convert str index to column (all single-width before here except box chars)
            s.click(i + 1 + off, y + 1, t=.4); return
    print("not found", label, pat)
for chip in ("fp", "conf", "draft", "retest", "fixed"):
    clickin("┃  Status", chip, 0); print(chip, "->", rowtext("┃  Status"))
clickin("┃  Evidence", "[x]", 1); print(rowtext("┃  Evidence"))
clickin("┃  Redact", "[x]", 1); print(rowtext("┃  Redact"))
clickin("┃  Format", "JSON", 1); print(rowtext("┃  Format"), rowtext("┃  Redact"))
clickin("┃  Findings  ", "Selected", 1); print(rowtext("┃  Findings  "))
clickin("┃  Findings  ", "Filtered", 1); print(rowtext("┃  Findings  "), "|", [l for l in s.sc.lines() if "No filter" in l or "Filtered" in l][-1][14:90])
clickin("┃  Findings  ", "All", 1); print(rowtext("┃  Findings  "))
# all statuses off -> Enter
for chip in ("fp", "conf", "draft", "retest", "fixed"): clickin("┃  Status", chip, 0)
print(rowtext("┃  Status"))
s.send(b"\r", 1.0); sh(s, "none statuses", (9, 22)); print(status(s))
print("alive", s.alive()); s.kill()
