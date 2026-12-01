exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L10_lib2.py")).read())
# include limited to one port: does the batch (and a single run) respect it?
P = 41000
SC = '[[include]]\nhost = "127.0.0.1"\n\n[[exclude]]\nport = "41001"\n'
h = boot_hosts({"127.0.0.1": [P, P+1, P+2]}, SC)
palette(h, "Run action on matching")
h.send(ENTER, 1.0)
h.send(ENTER, 1.5)
show(h, 1, rows, "confirm"); h.send(ENTER, 3.0)
print(h.lines()[rows-1])
h.pump(6)
print(runs())
h.send(b"\x1bJ", 1.0)
show(h, 1, 11, "jobs")
# single run on 41000
h.goto("Target")
to_services(h)
sel(h, P)
h.send(b"\x1bm", .8)
h.send(ENTER, .8)
h.send(ENTER, 1.2)
show(h, 1, 12, "single run 41000")
h.quit()
