exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L10_lib2.py")).read())
# hostile remembered edit (-request / an absolute path) planted in a project manifest: batch must not run it
P = 41000
SC = '[[include]]\nhost = "127.0.0.0/24"\n'
h = boot_hosts({"127.0.0.1": [P, P+1, P+2]}, SC)
sel(h, P)
h.send(b"\x1bm", .8)
h.send(ENTER, .8)
h.send(ENTER, 1.2)
h.send(b"e", 1.0)
for i in range(14):
    h.send(b"\t", .1)
h.send(b"-fc", .2)
h.send(b"\t", .2)
h.send(b"404", .2)
h.send(ENTER, 1.2)
h.send(b"\x1b", .8)
h.quit()
mf = J + "/data/projects/default/project.toml"
t = open(mf).read()
open(mf, "w").write(t.replace('"-fc", "404"', '"-request", "/etc/passwd"'))
print(open(mf).read()[-400:])
h = H(rows, cols, extra=("--project", "default"))
h.port = 0
to_services(h)
h.pump(1)
show(h, 1, 8, "restarted")
palette(h, "Run action on matching")
h.send(ENTER, 1.0)
h.send(ENTER, 1.5)
show(h, 1, rows, "batch confirm with hostile edit")
h.send(b"\x1b", .5)
print(runs())
h.quit()
