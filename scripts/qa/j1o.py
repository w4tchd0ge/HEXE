import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from j1lib import *
for name in ("bidi", "zw", "combining", "dup", "dup2", "longchord"):
    d = os.path.join(Q, "cfg_h_" + name)
    t = T(30, 200, args=["--project", "j1h", "--config-dir", d, "--data-dir", os.path.join(Q, "data1")])
    t.send("\x1b2", .4)
    print("==", name); print(t.sc.lines()[-1].strip()[:300])
    # look for notification detail: open palette search "log"? print raw toast bytes
    import re
    raw = t.raw.decode("utf8", "replace")
    m = [x for x in re.findall(r"Config[^\x1b]{0,300}", raw)][:2]
    print([ascii(x[:260]) for x in m])
    t.kill()
