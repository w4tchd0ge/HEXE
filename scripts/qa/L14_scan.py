#!/usr/bin/env python3
"""Search every file under a directory (sqlite cells and zstd blobs decoded) for a needle. usage: L14_scan.py DIR NEEDLE..."""
import os, sys, sqlite3, subprocess, shutil, tempfile

root = sys.argv[1]; needles = [n.encode() for n in sys.argv[2:]]
MAGIC = b"\x28\xb5\x2f\xfd"


def zdecode(b):
    out = []
    i = b.find(MAGIC)
    while i >= 0:
        r = subprocess.run(["zstd", "-dc"], input=b[i:], capture_output=True)
        if r.stdout: out.append(r.stdout)
        i = b.find(MAGIC, i + 1)
    return b"".join(out)


def check(label, b):
    hits = []
    for src, data in (("raw", b), ("zstd", zdecode(b) if MAGIC in b else b"")):
        for n in needles:
            if n in data: hits.append("%s:%s" % (src, n.decode()))
    if hits: print("LEAK", label, hits)
    return bool(hits)


leaks = 0; files = 0
for d, _, fs in os.walk(root):
    for f in fs:
        p = os.path.join(d, f)
        if p.endswith("/cfg/config.toml"): continue
        try: b = open(p, "rb").read()
        except Exception: continue
        files += 1
        leaks += check(p, b)
        if b.startswith(b"SQLite format 3"):
            tmp = tempfile.mkdtemp(); q = os.path.join(tmp, "x.db"); shutil.copy(p, q)
            for ext in ("-wal", "-shm"):
                if os.path.exists(p + ext): shutil.copy(p + ext, q + ext)
            try:
                c = sqlite3.connect(q)
                for (t,) in c.execute("select name from sqlite_master where type='table'").fetchall():
                    try:
                        for row in c.execute('select * from "%s"' % t):
                            for cell in row:
                                if isinstance(cell, str): cell = cell.encode()
                                if isinstance(cell, bytes): leaks += check("%s[%s]" % (p, t), cell)
                    except Exception as e: print("skip table", t, e)
            except Exception as e: print("sqlite fail", p, e)
            shutil.rmtree(tmp, ignore_errors=True)
print("scanned %d files, leaks: %d" % (files, leaks))
