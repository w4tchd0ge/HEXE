exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s6lib.py")).read())
import base64, glob
h = s6boot(60, 200, kc="memory")
open(J + "/echoforms", "w").write("1")
nmap_xml(J + "/scan.xml", [(445, "microsoft-ds", False), (8080, "http", False)])
to_services(h); import_file(h, J + "/scan.xml")
setup_creds(h)
open_run(h, 3, 0); h.send(ENTER, 2.0)
open_run(h, 2, 0); h.send(ENTER, 2.0)
open_run(h, 1, 0); h.send(ENTER, 2.0)
h.send(b"\x1bJ", 1.5)
for i in range(3):
    for l in h.lines()[27:45]:
        if "FORM" in l or "FAKE" in l or "Output" in l: print(l.rstrip(" │")[:190])
    print("-----"); h.send(UP, .8)
print("RECEIVED:\n" + open(J + "/received.txt").read())
# Results tab, Logger
for chord in (b"\x1b0", b"\x1b4"):
    pass
# grep for canary everywhere except my own files
hits = []
for root, ds, fs in os.walk(J):
    for f in fs:
        p = os.path.join(root, f)
        if f in ("received.txt", "nxc.log", "echoforms") or f == "bin": continue
        if "/bin" in p and p.startswith(J + "/bin"): continue
        try: d = open(p, "rb").read()
        except Exception: continue
        for form in (CANARY.encode(), base64.b64encode(CANARY.encode())[:16], CANARY.encode().hex().encode()):
            if form in d: hits.append((p, form))
print("canary hits (live app):", hits)
h.quit()
hits = []
for root, ds, fs in os.walk(J):
    for f in fs:
        p = os.path.join(root, f)
        if f in ("received.txt", "nxc.log", "echoforms") or p.startswith(J + "/bin"): continue
        try: d = open(p, "rb").read()
        except Exception: continue
        for form in (CANARY.encode(), base64.b64encode(CANARY.encode())[:16], CANARY.encode().hex().encode()):
            if form in d: hits.append((p, form))
print("canary hits (after quit):", hits)
