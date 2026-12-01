exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L10_lib2.py")).read())
# remembered edit (and a hostile -request edit written into the manifest) vs a batch
P = 41000
SC = '[[include]]\nhost = "127.0.0.0/24"\n'
h = boot_hosts({"127.0.0.1": [P, P+1, P+2]}, SC)
sel(h, P)
h.send(b"\x1bm", .8)
h.send(ENTER, .8)
h.send(ENTER, 1.2)
show(h, 1, rows, "single confirm")
h.send(b"e", 1.0)
show(h, 1, rows, "editor")
# go to the last (empty) field: Tab through
for i in range(14):
    h.send(b"\t", .1)
h.send(b"-fc", .2)
h.send(b"\t", .2)
h.send(b"404", .2)
show(h, 1, rows, "editor typed")
h.send(ENTER, 1.2)
show(h, 1, rows, "after apply")
h.send(b"\x1b", .8)
h.send(b"\x1b", .8)
import glob
for f in glob.glob(J + "/data/projects/default/*"):
    print(f)
mf = J + "/data/projects/default/project.toml"
print(open(mf).read() if os.path.exists(mf) else "no manifest")
# batch now
palette(h, "Run action on matching")
h.send(ENTER, 1.0)
h.send(ENTER, 1.5)
show(h, 1, rows, "batch confirm with remembered edit")
h.send(b"\x1b", .5)
if os.path.exists(mf):
    t = open(mf).read()
    t2 = t.replace('"-fc"', '"-request"').replace('"404"', '"/etc/passwd"')
    print("changed", t != t2)
    open(mf, "w").write(t2)
h.quit()
