exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s6lib.py")).read())
# A stored credential (memory keychain) that a fake nxc prints split by colour codes / mid-line. Then inspect screen + project files.
import sqlite3, glob
cols = int(os.environ.get("COLS", "100")); rows = int(os.environ.get("ROWS", "40"))
h = s6boot(rows, cols, kc="memory")
FAKE = open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "L2_k_tool.py")).read()
t_start = time.time()
open(J + "/bin/nxc", "w").write(FAKE); os.chmod(J + "/bin/nxc", 0o755)
nmap_xml(J + "/scan.xml", [(445, "microsoft-ds", False), (8080, "http", False)])
to_services(h); import_file(h, J + "/scan.xml")
setup_creds(h)
open_run(h, 7, 0); h.send(ENTER, 1.0); h.wait("DONE-MARKER|Exited with", float(os.environ.get("WAIT","60"))); print("finish-wait", round(time.time()-t_start,1))
h.send(b"\x1bJ", 1.5); show(h, 1, rows, "jobs")
txt = h.text()
print("CANARY on screen:", CANARY in txt, "| fragments:", [f for f in (CANARY[:9], CANARY[5:], "s3cr3t", "Zx9") if f in txt])
print("CANARY in raw pty:", CANARY.encode() in h.raw)
h.quit(); time.sleep(1)
# project files
hits = []
for root, d, fs in os.walk(J):
    for f in fs:
        p = os.path.join(root, f)
        if "/bin/" in p or p.endswith("received.txt") or p.endswith("nxc.log"): continue
        try: b = open(p, "rb").read()
        except OSError: continue
        for frag in (CANARY, "Zx9-s3cr3t", "s3cr3t"):
            if frag.encode() in b: hits.append((p, frag))
print("plain-file hits:", hits)
# decompress sqlite blobs
for db in glob.glob(J + "/data/projects/default/*.sqlite"):
    con = sqlite3.connect(db)
    for (t,) in con.execute("select name from sqlite_master where type='table'"):
        cols_ = [r[1] for r in con.execute("pragma table_info(%s)" % t)]
        for row in con.execute("select * from %s" % t):
            for c, v in zip(cols_, row):
                bs = v if isinstance(v, bytes) else (v.encode() if isinstance(v, str) else None)
                if not bs: continue
                cands = [bs]
                if isinstance(v, bytes):
                    r = subprocess.run(["zstd", "-dc"], input=v, capture_output=True)
                    if r.returncode == 0: cands.append(r.stdout)
                for b in cands:
                    for frag in (CANARY, "Zx9-s3cr3t", "s3cr3t", "CaNaR"):
                        if frag.encode() in b: print("DB HIT", os.path.basename(db), t, c, frag, b[:80])
                    if t.startswith("job") and isinstance(v, bytes) and b is not bs: print("DB", t, c, len(b))
print("done")
