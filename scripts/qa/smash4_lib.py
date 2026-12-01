import sys
sys.path.insert(0, "/home/user/HEXE/.claude/worktrees/agent-a22252501133982ef/scripts/qa")
from smash_env import *


def edtext(h):
    r = req_pane(h)
    out = []
    for l in r.split("\n")[3:]:
        if l.startswith(("┃", "│")):
            out.append(re.sub(r"^[┃│]\s*\d*\s?", "", l).rstrip("┃│ ").rstrip())
    return out


def leaks(h):
    return sum(l.count("<") + l.count(">") for l in edtext(h))


def fresh(kbd=True):
    h = start(kbd=kbd)
    to_recast(h)
    for i in range(4):
        h.send(b"\x1b[15~", 0.7)
        h.send(b"\x1b[B" * 5 + b"X-T%d: 1" % i, 0.2)
    h.send(b"\x1b[15~", 0.7)
    return h
