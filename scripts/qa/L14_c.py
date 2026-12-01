exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L14_lib2.py")).read())
# burst with a refused import, same-output, restart persistence
h = s5boot(rows, cols, scope=SCOPE)
mkfx()
fake_nmap_map({"127.0.0.1": "real.xml", "127.0.0.2": "real.xml", "127.0.0.3": "two.xml", "127.0.0.4": "cut.xml", "127.0.0.5": "normal_hosts.nmap", "127.0.0.6": "down.xml", "127.0.0.7": "zoned.xml"}, sleep=1)
h.goto("Tools")
for t in ("127.0.0.1", "127.0.0.2", "127.0.0.3", "127.0.0.4"):
    h.send(b"n", .5); h.paste(t.encode(), .2); h.send(ENTER, .5); h.send(ENTER, .2)
print("BURST:", watch(h, 7))
show(h, 1, rows, "jobs")
h.clickt(r"#1 ", ymin=3)
results_tab(h)
for n in range(4):
    show(h, 12, rows, "results job %d" % (n + 1))
    h.send(b"\x1b", .2); h.clickt(r"#%d " % (n + 2), ymin=3); results_tab(h)
h.quit(); h.pump(1)
h2 = H(rows, cols, extra=("--project", "default"))
h2.goto("Tools"); h2.pump(.5)
show(h2, 1, rows, "restart")
for n in range(4):
    h2.clickt(r"#%d " % (n + 1), ymin=3, t=.5)
    results_tab(h2)
    show(h2, 12, rows, "restart results job %d" % (n + 1))
h2.quit()
