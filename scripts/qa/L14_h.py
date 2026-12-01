exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L14_lib2.py")).read())
# concurrent nmap jobs into the same hosts, then kill -9 the fake nmap children and the app mid-job
h = s5boot(rows, cols, scope=SCOPE)
mkfx()
fake_nmap_map({"127.0.0.1": "real.xml", "127.0.0.2": "secret.xml", "127.0.0.3": "two.xml", "127.0.0.4": "real.xml", "127.0.0.5": "zoned.xml", "127.0.0.6": "down.xml", "127.0.0.7": "cut.xml"}, sleep=2)
h.goto("Tools")
for t in ("127.0.0.1", "127.0.0.2", "127.0.0.3", "127.0.0.4", "127.0.0.5", "127.0.0.6", "127.0.0.7", "127.0.0.1"):
    h.send(b"n", .4); h.paste(t.encode(), .1); h.send(ENTER, .4); h.send(ENTER, .1)
print("BURST:", watch(h, 14))
show(h, 1, 11, "jobs")
to_services(h); h.pump(.8); show(h, 1, rows, "services")
h.goto("Tools"); h.pump(.3)
h.quit()
