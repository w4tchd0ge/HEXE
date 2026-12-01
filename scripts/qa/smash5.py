import sys, random
sys.path.insert(0, "/home/user/HEXE/.claude/worktrees/agent-a22252501133982ef/scripts/qa")
from smash_env import *
from smash4_lib import fresh, leaks, edtext

forms = [
    ("44:60;6u (alt keys)", b"\x1b[44:60;6u", b"\x1b[46:62;6u"),
    ("44;6u", b"\x1b[44;6u", b"\x1b[46;6u"),
    ("60;6u shifted keycode", b"\x1b[60;6u", b"\x1b[62;6u"),
    ("60;5u ctrl only", b"\x1b[60;5u", b"\x1b[62;5u"),
    ("44;5u ctrl,", b"\x1b[44;5u", b"\x1b[46;5u"),
    ("60;2u shift<", b"\x1b[60;2u", b"\x1b[62;2u"),
    ("44;2u shift,", b"\x1b[44;2u", b"\x1b[46;2u"),
    ("60:44;6u", b"\x1b[60:44;6u", b"\x1b[62:46;6u"),
    ("60;6:1u press", b"\x1b[60;6:1u", b"\x1b[62;6:1u"),
    ("44;6:3u release", b"\x1b[44;6:3u", b"\x1b[46;6:3u"),
    ("44;6:2u repeat", b"\x1b[44;6:2u", b"\x1b[46;6:2u"),
    ("60;6;60u assoc text", b"\x1b[60;6;60u", b"\x1b[62;6;62u"),
    ("44;6;60u assoc text", b"\x1b[44;6;60u", b"\x1b[46;6;62u"),
    ("legacy <", b"<", b">"),
    ("ESC < (alt+shift+,)", b"\x1b<", b"\x1b>"),
]
for nm, p, n in forms:
    h = fresh()
    h.send(p + n + p + n, 0.6)
    t = edtext(h)
    print("%-26s leaks=%d  req lines changed: %s" % (nm, leaks(h), [l for l in t if l.strip() and not l.startswith(("GET", "Host", "User", "Accept", "Proxy", "X-T"))][:3]))
    h.close()
stop()
