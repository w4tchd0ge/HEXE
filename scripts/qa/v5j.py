import os, sys, shutil, json, stat
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v5lib.py")).read())
F = QA + "/../files/"
shutil.rmtree(HOME, ignore_errors=True); os.makedirs(HOME)
fresh()
s = mk(30, 100, env=dict(NOTOOLS))
go_findings(s)
do_import(s, F + "hostile.json"); print("import:", status(s))
def dl(a=7, b=22, t=""): sh(s, t, (a, b))
def clk(pat, off=1, nth=0, b=0):
    p = s.find(pat)
    if not p: print("NOT FOUND", pat); return
    x, y = p[nth]; s.click(x + off, y, b=b, t=.4)
# right-click on list row -> menu
s.click(10, 8, b=2, t=.5); sh(s, "ctx menu", (5, 28))
clk("Export findings…", 2) if s.find("Export findings…") else print("no export in menu")
dl(6, 24, "opened via menu")
clk("Markdown folder"); dl(10, 20, "folder")
clk("JSON"); dl(10, 20, "json")
clk("Selected F-6"); dl(10, 20, "selected")
clk("All 6"); dl(10, 20, "all")
clk("fp", 0); dl(10, 20, "fp on")
clk("draft", 0); dl(10, 20, "draft off")
clk(r"\[x\] include", 1); dl(10, 20, "evidence off")
clk(r"\[ \] mask", 1); dl(10, 20, "redact on")
clk(r"~/hexe-findings", 3); s.send(b"Q", .2); dl(10, 20, "path click+type")
# hover over chips: print a style diff
p = s.find("Markdown folder")[0]
before = style(s, p[0] + 2, p[1]); move(s, p[0] + 2, p[1]); after = style(s, p[0] + 2, p[1]); print("hover style", before, after)
clk("Cancel", 2); dl(6, 24, "after cancel click"); print("status:", status(s))
# reopen and export by button
pal(s, "Export findings"); clk("Export \\]", 3) if False else None
p = [x for x in s.find(r"\[ Export \]")]; print(p)
s.click(p[0][0] + 3, p[0][1], t=1.2); print(status(s)); print(os.listdir(HOME))
# click outside dialog
pal(s, "Export findings"); s.click(2, 25, t=.5); dl(6, 24, "click outside");
s.send(b"\x1b", .3)
# double and triple click in path
pal(s, "Export findings"); clk("~/hexe-findings", 3); s.dbl(*[(a + 4) for a in (s.find("~/hexe-findings")[0][0],)], s.find("~/hexe-findings")[0][1]); dl(14, 20, "dbl on path")
s.send(b"\x1b", .3)
if "Export findings" in s.text(): s.send(b"\x1b", .3)
# import dialog mouse
pal(s, "Import findings"); p = s.find(r"\[ Cancel \]"); s.click(p[0][0] + 3, p[0][1], t=.4); print("import cancel ->", "Import findings" in s.text())
pal(s, "Import findings"); s.send(F + "hostile.json", .2); p = s.find(r"\[ Import \]"); s.click(p[0][0] + 3, p[0][1], t=1.2); sh(s, "import click collision", (6, 24))
print("alive", s.alive())
s.kill()
