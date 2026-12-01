"""S3: tool installed after launch -> row enabled without config change? S23_ID=r"""
import os, re, string
os.environ.setdefault("S23_ID", "r")
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "s23lib.py")).read())
s = boot(40, 140, scope=SCOPE42, tools=("nmap", "sslscan"))
to_services(s)
import_file(s, Q + "/hostile.xml")
pick(s, "192.0.2.42", 2)


def ffuf_row():
    open_run(s)
    r = [l.split("┃")[3].strip() for l in s.sc.lines() if len(l.split("┃")) >= 5 and "ffuf: common" in l]
    s.send(ESC, .3); s.send(ESC, .3)
    return r


print("before install:", ffuf_row())
os.symlink(Q + "/bin/ffuf", s.bd + "/ffuf")
for t in (1, 3, 6):
    s.pump(t)
    print("after install +%ds:" % t, ffuf_row())
# move to another service and back
pick(s, "192.0.2.42", 3); pick(s, "192.0.2.42", 2)
print("after re-pick:", ffuf_row())
# scope change triggers refresh?
s.send(b"u", .5)
print("after u:", ffuf_row())
