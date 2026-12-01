exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s6lib.py")).read())
h = s6boot(60, 200, kc="memory")
nmap_xml(J + "/scan.xml", [(445, "microsoft-ds", False), (8080, "http", False)])
to_services(h); import_file(h, J + "/scan.xml")
setup_creds(h)
open_run(h, 3, 0); h.send(ENTER, 2.5)   # file
show(h, 3, 30, "after file run")
h.send(b"\x1bJ", 1.5); show(h, 1, 30, "jobs")
for k in (b"\x1b6", b"\x1b7", b"\x1b8", b"\x1b9"):
    pass
print(open(J + "/nxc.log").read() if os.path.exists(J + "/nxc.log") else "no log")
h.quit()
