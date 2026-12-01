import sys, os, re, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from j1lib import *
ARGS = ["--project", "j1g", "--config-dir", os.path.join(Q, "cfg1"), "--data-dir", os.path.join(Q, "data1"),
        "--log-dir", os.path.join(Q, "logs")]
t = T(24, 80, args=ARGS, env={"HEXE_TEST_PANIC": "1"})
t.pump(2)
raw = t.raw.decode("utf8", "replace")
print("alive", t.alive())
print("modes:", re.findall(r"\x1b\[\?[0-9;]*[hl]|\x1b\[[<>=][0-9;]*u", raw))
print("tail:", ascii(re.sub(r"\x1b\[[0-9;:?<>=]*[ -/]*[@-~]", " ", raw)[-300:]))
t.kill()
