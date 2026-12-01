exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s6lib.py")).read())
# A stored credential (memory keychain) that a fake nxc prints split by colour codes / mid-line. Then inspect screen + project files.
import sqlite3, glob
cols = int(os.environ.get("COLS", "100")); rows = int(os.environ.get("ROWS", "40"))
h = s6boot(rows, cols, kc="memory")
FAKE = r'''#!/bin/bash
if [ "$1" = "--version" ]; then echo "nxc 1.0.0"; exit 0; fi
SEC=""; for a; do [ -f "$a" ] && SEC="$(cat "$a")"; done
echo "plain: $SEC"
printf 'colour: %s\033[31m%s\033[0m%s\n' "${SEC:0:5}" "${SEC:5:4}" "${SEC:9}"
printf 'osc: %s\033]0;x\007%s\n' "${SEC:0:3}" "${SEC:3}"
printf 'prog: %s' "${SEC:0:6}"; sleep 0.5; printf '%s\n' "${SEC:6}"
printf 'cr: %s\r' "${SEC:0:8}"; sleep 0.3; printf '\033[2Kcr2: %s%s\n' "${SEC:0:8}" "${SEC:8}"
printf 'esc: %s\033[1m%s\033[0m\n' "${SEC:0:2}" "${SEC:2}"
echo "tail: ${SEC:4:6}" >&2
printf 'split-err: %s' "${SEC:0:7}"; sleep 0.3; echo "${SEC:7}" >&2
printf 'zw: %s\342\200\213%s\n' "${SEC:0:4}" "${SEC:4}"
printf 'nul: %s\000%s\n' "${SEC:0:4}" "${SEC:4}"
printf 'bs: %s\010%s\n' "${SEC:0:4}" "${SEC:4}"
printf 'charset: %s\033(B%s\n' "${SEC:0:4}" "${SEC:4}"
printf 'c1: %s\302\233m%s\n' "${SEC:0:4}" "${SEC:4}"
printf 'dcs: %s\033Pq\033\\\\%s\n' "${SEC:0:4}" "${SEC:4}"
printf 'bidi: %s\342\200\256%s\n' "${SEC:0:4}" "${SEC:4}"
printf 'upper: %s\n' "$(echo "$SEC" | tr a-z A-Z)"
exit 0
'''
open(J + "/bin/nxc", "w").write(FAKE); os.chmod(J + "/bin/nxc", 0o755)
nmap_xml(J + "/scan.xml", [(445, "microsoft-ds", False), (8080, "http", False)])
to_services(h); import_file(h, J + "/scan.xml")
setup_creds(h)
open_run(h, 7, 0); h.send(ENTER, 5.0)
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
                    if t.startswith("job") and isinstance(v, bytes) and b is not bs: print("DB", t, c, repr(b[:600]))
print("done")
