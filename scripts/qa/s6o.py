exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s6lib.py")).read())
h = s6boot(60, 200, kc="memory")
nmap_xml(J + "/scan.xml", [(445, "microsoft-ds", False), (8080, "http", False)])
to_services(h); import_file(h, J + "/scan.xml")
setup_creds(h)
open_run(h, 3, 0); h.send(ENTER, 2.0)   # file, alice
open_run(h, 2, 0); h.send(ENTER, 2.0)   # env; may need ENTER for dialog
open_run(h, 1, 0); h.send(ENTER, 2.0)  # argv
h.send(b"\x1bJ", 1.5)
for i in range(3):
    show(h, 28, 40, "job %d output" % i)
    h.send(UP, .8)
print("tmp leftovers:", os.listdir(J + "/tmp"))
open(J + "/screen_all.txt", "w").write(h.text())
h.quit()
print("tmp leftovers after quit:", os.listdir(J + "/tmp"))
