"""Scan every sqlite blob/text under J/data (and raw files), decompressing zstd frames, for canaries.
Usage: python3 -I L8_scan.py CANARY [CANARY...]   (default: the standard list)"""
import os, sys, glob, sqlite3, subprocess, shutil, tempfile
ROOT = os.path.abspath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", ".."))
J = os.path.join(ROOT, "target", "qa", "j5")
CAN = sys.argv[1:] or ["CANARY_BEARER_aa11", "CANARY_PROXYAUTH_bb22", "CANARY_XSESS_cc33", "CANARY_PRIVTOK_dd44",
                       "CANARY_QUOTEDHDR_ee55", "CANARY_COOKIE_ff66", "CANARY_PASS_gg77", "CANARY_QKEY_hh88",
                       "CANARY_URLPW_ii99", "CANARY_XAPI_jj00", "CANARY_LONGH_kk11", "CANARY_CONFIG_zz"]
ZMAGIC = b"\x28\xb5\x2f\xfd"
found = {}


def note(c, where):
    found.setdefault(c, set()).add(where)


def zdec(b):
    p = subprocess.run(["zstd", "-dc"], input=b, capture_output=True)
    return p.stdout


def check(data, where):
    for c in CAN:
        if c.encode() in data: note(c, where)
    i = data.find(ZMAGIC)
    n = 0
    while i >= 0 and n < 200:
        out = zdec(data[i:])
        if out:
            for c in CAN:
                if c.encode() in out: note(c, where + " (zstd)")
        i = data.find(ZMAGIC, i + 4); n += 1


tmp = tempfile.mkdtemp(dir=os.path.join(ROOT, "target"))
for f in glob.glob(J + "/data/**/*", recursive=True):
    if not os.path.isfile(f): continue
    raw = open(f, "rb").read()
    check(raw, os.path.relpath(f, J))
    if raw.startswith(b"SQLite format 3"):
        d = os.path.join(tmp, os.path.basename(f))
        for suf in ("", "-wal", "-shm"):
            if os.path.exists(f + suf): shutil.copy(f + suf, d + suf)
        try:
            con = sqlite3.connect(d)
            for (t,) in con.execute("select name from sqlite_master where type='table' and name not like '%fts%'").fetchall():
                for row in con.execute('select * from "%s"' % t):
                    for v in row:
                        if isinstance(v, bytes): check(v, "%s:%s blob" % (os.path.basename(f), t))
                        elif isinstance(v, str):
                            for c in CAN:
                                if c in v: note(c, "%s:%s text" % (os.path.basename(f), t))
        except Exception as e:
            print("sqlite err", f, e)
shutil.rmtree(tmp, ignore_errors=True)
for c in CAN:
    print(c, sorted(found.get(c, [])) or "clean")
