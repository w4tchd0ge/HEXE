import sqlite3, subprocess, glob, re, sys
sec = rb"CaNaRy-Zx9-s3cr3t"
db = glob.glob("target/qa/j5/data/projects/default/assets.sqlite")[0]
con = sqlite3.connect(db)
for col in ("output", "transcript"):
    v = con.execute("select %s from jobs" % col).fetchone()[0]
    d = subprocess.run(["zstd", "-dc"], input=v, capture_output=True).stdout or v
    print(col, len(v), len(d))
    n = 0
    for m in re.finditer(rb"(Zx9|CaNaR|s3cr3t)", d):
        n += 1
        if n < 6: print(" hit", m.group(0), repr(d[max(0, m.start()-70):m.end()+40]))
    print(" frag hits", n)
    if col == "output": open("/tmp/out.bin", "wb").write(d)
