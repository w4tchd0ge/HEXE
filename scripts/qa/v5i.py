import os, sys, shutil, json, stat
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v5lib.py")).read())
F = QA + "/../files/"
os.system("chmod -R u+rwx %s 2>/dev/null" % HOME)
shutil.rmtree(HOME, ignore_errors=True); os.makedirs(HOME)
fresh()
s = mk(30, 100, env=dict(NOTOOLS))
go_findings(s)
do_import(s, F + "hostile.json"); print("import:", status(s))
def dlgrows(a=8, b=22): sh(s, "", (a, b))
pal(s, "Export findings")
s.send(DOWN * 5, .2)
# empty path
s.send(b"\x7f", .2); s.send(b"\r", 1.0); print("empty path ->", status(s)); dlgrows(14, 22)
# paste with newline and ESC
s.paste("~/pa\nste\x1b[31m.md"); dlgrows(14, 22)
s.send(b"\r", 1.0); print("paste ->", status(s)); print(os.listdir(HOME))
for f in os.listdir(HOME): print(repr(f))
s.send(b"\x1b", .3)
if "Export findings" in s.sc.text(): s.send(b"\x1b", .3)
# whitespace path
pal(s, "Export findings"); s.send(DOWN * 5, .2); s.send(b"   ", .2); s.send(b"\r", 1.0); print("spaces ->", status(s)); dlgrows(14, 22)
s.send(b"\x1b", .3)
if "Export findings" in s.sc.text(): s.send(b"\x1b", .3)
# resize mid-dialog
pal(s, "Export findings"); s.send(DOWN * 5, .2)
for (r, c) in ((16, 60), (8, 20), (60, 200), (24, 80), (3, 10), (30, 100)):
    s.size(r, c); s.pump(.6); print("resize", r, c, "alive", s.alive())
    if r in (16, 60, 24) : sh(s, "resize %dx%d" % (c, r))
s.send(b"~/rz.md", .3)
s.send(b"\r", 1.0); print(status(s)); print(os.path.exists(HOME + "/rz.md"))
# rapid input: hammer Enter x20
pal(s, "Export findings"); s.send(DOWN * 5, .2); s.send(b"~/rapid.md", .2)
os.write(s.fd, b"\r" * 20); s.pump(1.5); print("rapid ->", status(s)); print(s.text().count("Replace"))
s.send(b"\x1b", .3); s.send(b"\x1b", .3)
print("alive", s.alive())
s.kill()
