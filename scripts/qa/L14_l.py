exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L14_lib2.py")).read())
# nmap job edge cases: empty stdout, normal output (-oN style), kill -9, binary, huge line, nonzero exit with valid XML
h = s5boot(rows, cols, scope=SCOPE)
mkfx()
open(FX + "empty.out", "w").write("")
fake_nmap_map({"127.0.0.1": "empty.out", "127.0.0.2": "normal_hosts.nmap", "127.0.0.4": "bin.dat", "127.0.0.5": "ffuf.json", "127.0.0.6": "u16.xml", "127.0.0.7": "down.xml"})
open(J + "/bin/nmap", "a").write("")
# patch: 127.0.0.3 kills itself, 127.0.0.8 exits 1 after valid XML
s = open(J + "/bin/nmap").read().replace("case \"$t\" in\n", "case \"$t\" in\n  127.0.0.3) kill -9 $$ ;;\n  127.0.0.8) cat %sreal.xml; exit 1 ;;\n" % FX)
open(J + "/bin/nmap", "w").write(s)
h.goto("Tools")
for t in ("127.0.0.1", "127.0.0.2", "127.0.0.3", "127.0.0.4", "127.0.0.5", "127.0.0.6", "127.0.0.7", "127.0.0.8"):
    h.send(b"n", .4); h.paste(t.encode(), .1); h.send(ENTER, .4); h.send(ENTER, 1.2)
    print(t, "->", watch(h, 1.5)[-2:])
h.pump(1); show(h, 1, 11, "jobs")
for n in range(8, 0, -1):
    h.clickt(r"#%d " % n, ymin=3, t=.4); results_tab(h); show(h, 12, rows - 1, "results #%d" % n)
to_services(h); h.pump(.8); show(h, 3, rows - 1, "services")
print("alive", h.alive())
h.quit()
