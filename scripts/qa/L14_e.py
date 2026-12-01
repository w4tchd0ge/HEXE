exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L14_lib2.py")).read())
# Secrets: an NSE service action whose template carries --script-args secrets (job), then a file import whose XML args carry them.
PORT = freeport(); srv = serve(PORT)
extra = '''
[[actions]]
id = "qa.nmap.secret"
label = "nmap: QA secret script"
tool = "nmap"
class = "active"
match = { port = [%d] }
args = ["-Pn", "-sV", "-p", "{port}", "--script", "http-title", "--script-args", "%s", "-oX", "-", "{ip}"]
output = "nmap-xml"
''' % (PORT, SECRET_ARGS)
h = s5boot(rows, cols, scope=SCOPE, cfg_extra=extra)
mkfx(); fake_nmap_map({"127.0.0.1": "secret.xml"}, sleep=1)
nmap_xml(J + "/svc.xml", [(PORT, "http", False)])
to_services(h); import_file(h, J + "/svc.xml")
sel(h, PORT)
h.send(b"\x1bm", .8); h.send(ENTER, .6); h.send(DOWN, .2); h.send(DOWN, .2)
show(h, 1, rows, "submenu")
h.send(ENTER, 1.0); show(h, 1, rows, "confirm")
print("SECRET-IN-CONFIRM:", CANARY in h.text())
h.send(ENTER, .3)
seen = watch(h, 4)
print("TOASTS:", seen)
print("SECRET-ON-SCREEN:", CANARY in h.text())
show(h, 1, rows, "after run")
# Tools tab job list / output / results
h.goto("Tools"); h.pump(.5)
print("SECRET-ON-TOOLS:", CANARY in h.text()); show(h, 1, rows, "tools")
results_tab(h); print("SECRET-ON-RESULTS:", CANARY in h.text()); show(h, 12, rows, "results")
# services detail imports
to_services(h); h.pump(.5)
sel(h, PORT); h.send(b"\x1b[D", .3)
for i in range(3): h.send(b"\x1b[A", .2)
show(h, 1, rows, "services detail")
print("SECRET-ON-SERVICES:", CANARY in h.text())
# now a file import whose XML args carries them
import_file(h, FX + "secret.xml"); h.pump(1.0); show(h, 1, rows, "after file import")
print("SECRET-AFTER-FILE-IMPORT:", CANARY in h.text())
h.send(b"\x1b", .3)
sel(h, 80)
h.send(b"\x1b[D", .3); show(h, 1, rows, "detail 2")
print("SECRET-DETAIL:", CANARY in h.text())
h.goto("Tools"); h.pump(.5)
h.clickt(r"#1 ", ymin=3); h.click(30, 16, t=.4)
for k in (b"\x1b[H", b"g", b"\x1b[5~"): h.send(k, .3)
for _ in range(3): h.wheel(30, 16, -1) if hasattr(h, "wheel") else None
show(h, 12, rows, "output scrolled to top")
print("SECRET-IN-OUTPUT-TOP:", CANARY in h.text())
h.quit(); h.pump(1)
print("scan:"); print(subprocess.run([sys.executable, os.path.join(os.path.dirname(os.path.abspath(__file__)), "L14_scan.py"), J, "Canary", "admin:", "SMB"], capture_output=True, text=True).stdout)
