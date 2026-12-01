"""S2: sizes, hostile render, raw-bytes check, copy host. S23_ID=v"""
import os, re, string
os.environ.setdefault("S23_ID", "v")
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "s23lib.py")).read())
s = boot(24, 80)
to_services(s)
import_file(s, Q + "/hostile.xml")
raw0 = len(s.raw)


def rawcheck(tag):
    # any raw ESC sequences other than CSI/SGR the app itself emits? look for OSC / payload bytes
    blob = s.raw[raw0:]
    bad = []
    if b"\x1b]" in blob: bad.append("OSC")
    if b"aGk=" in blob and b"\\x" not in blob: bad.append("payload")
    if b"\x07" in blob: bad.append("BEL")
    if "‮".encode() in blob: bad.append("RLO raw")
    print(tag, "raw-check:", bad or "clean", "ctl", s.sc.ctl)


for (r, c) in ((24, 80), (16, 60), (60, 200), (8, 20), (24, 80)):
    s.size(r, c); s.pump(.8)
    for ip in ("192.0.2.23", "192.0.2.25", "192.0.2.26", "192.0.2.20"):
        s.send(b"/", .2); s.send(b"\x15", .1); s.send(ip.encode(), .2); s.send(ENTER, .4)
        s.send(b"\x1b[H", .2)
        if ip.endswith(".23"):
            s.send(DOWN, .15); s.send(DOWN, .15); s.send(DOWN, .15)  # 80/tcp with banner
    sh(s, "%dx%d" % (c, r))
    print("alive", s.alive())
    rawcheck("%dx%d" % (c, r))
# host with 300-char name
s.size(24, 80); s.pump(.5)
s.send(b"/", .2); s.send(b"\x15", .1); s.send(b"192.0.2.25", .2); s.send(ENTER, .4); s.send(b"\x1b[H", .2)
sh(s, "300-char host")
# copy host / host:port on unverified host
s.send(b"\x1bm", .6)
sh(s, "host menu (unverified)", (3, 24))
s.raw_before = len(s.raw)
for x, y in s.find(r"Copy host\b"):
    pass
