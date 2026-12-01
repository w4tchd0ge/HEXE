#!/usr/bin/env python3
"""P0.3 QA: hostile hooks.toml cases against a running p03lib session.

usage: p03_hostile.py [case ...]   (app must already be running via p03lib.start())
"""
import hashlib
import os
import sys
import time

import p03lib as p

P = p.B + "/proj/hooks.toml"
G = p.B + "/cfg/hooks.toml"

GOOD = '[[hook]]\nid = "good"\non = "pre-send"\nset_header = { name = "X-G", value = "1" }\n'


def h(path):
    try:
        return hashlib.md5(open(path, "rb").read()).hexdigest()
    except OSError as e:
        return "ERR " + str(e)


def clear(path):
    try:
        os.chmod(path, 0o600)
    except OSError:
        pass
    try:
        os.unlink(path)
    except OSError:
        pass


def show(name, content=None, glob=None, size=None):
    clear(P)
    clear(G)
    if content is not None:
        open(P, "wb").write(content if isinstance(content, bytes) else content.encode())
    if glob is not None:
        open(G, "wb").write(glob.encode())
    before = (h(P), h(G))
    p.palette("Reload hooks")
    time.sleep(0.5)
    p.palette("Hooks…")
    print("=== " + name + " alive=" + str(p.alive()))
    print(p.box())
    p.keys("Down")
    p.keys("Enter", d=0.8)  # toggle a row (should never rewrite a not-loaded file)
    print("file changed after toggle:", before != (h(P), h(G)))
    p.keys("Escape")


def many(n):
    return "".join(
        f'[[hook]]\nid = "h{i}"\non = "pre-send"\nset_header = {{ name = "X-{i}", value = "v" }}\n\n' for i in range(n)
    )


CASES = {
    "unknown": lambda: show("unknown key", GOOD + '\n[[hook]]\nid="b"\non="pre-send"\nbogus=1\nremove_header="X"\n'),
    "two": lambda: show("two actions", '[[hook]]\nid="b"\non="pre-send"\nremove_header="X"\nset_header={name="A",value="b"}\n'),
    "nofit": lambda: show("action not fitting on", '[[hook]]\nid="b"\non="post-receive"\nremove_header="X"\n'),
    "dup": lambda: show("duplicate ids", GOOD + GOOD),
    "dupx": lambda: show("duplicate ids across files", GOOD, glob=GOOD),
    "300": lambda: show("300 hooks", many(300)),
    "250": lambda: show("250 hooks", many(250)),
    "huge": lambda: show("huge file", "# " + "x" * 300000 + "\n" + GOOD),
    "regex": lambda: show("catastrophic-looking regex", '[[hook]]\nid="r"\non="post-receive"\nmatch="(a+)+$"\n'),
    "crlf": lambda: show("CRLF value", '[[hook]]\nid="c"\non="pre-send"\nset_header={name="A",value="b\\r\\nX: y"}\n'),
    "crlfn": lambda: show("CRLF name", '[[hook]]\nid="c"\non="pre-send"\nset_header={name="A\\nB",value="b"}\n'),
    "var": lambda: show("var without host", '[[hook]]\nid="v"\non="pre-send"\nset_header={name="A",value="{{token}}"}\n'),
    "binary": lambda: show("binary garbage", bytes(range(256)) * 20),
    "empty": lambda: show("no hooks, empty file", ""),
    "none": lambda: show("no file at all", None),
    "globalbad": lambda: show("global broken, project good", GOOD, glob="[[hook\n"),
    "projbad": lambda: show("project broken, global good", "[[hook\n", glob=GOOD),
    "lineno": lambda: show("bad at line 5", GOOD + "\n\n[[hook]]\nid=\n"),
}


def fifo():
    clear(P)
    clear(G)
    os.mkfifo(P)
    p.palette("Reload hooks")
    time.sleep(1)
    p.palette("Hooks…")
    print("=== FIFO alive=" + str(p.alive()))
    print(p.box())
    p.keys("Escape")
    clear(P)


def symlink():
    clear(P)
    clear(G)
    open(p.B + "/target_hooks.toml", "w").write(GOOD)
    os.symlink(p.B + "/target_hooks.toml", P)
    p.palette("Reload hooks")
    p.palette("Hooks…")
    print("=== SYMLINK alive=" + str(p.alive()))
    print(p.box())
    p.keys("Enter", d=0.8)
    print("symlink survives toggle:", os.path.islink(P))
    p.keys("Escape")
    clear(P)


def unreadable():
    clear(P)
    clear(G)
    open(P, "w").write(GOOD)
    os.chmod(P, 0)
    p.palette("Reload hooks")
    p.palette("Hooks…")
    print("=== UNREADABLE alive=" + str(p.alive()))
    print(p.box())
    p.keys("Escape")
    clear(P)


def readonly():
    clear(P)
    clear(G)
    open(P, "w").write(GOOD)
    os.chmod(P, 0o444)
    os.chmod(p.B + "/proj", 0o555)
    p.palette("Reload hooks")
    p.palette("Hooks…")
    p.keys("Down")
    p.keys("Enter", d=1)
    print("=== READONLY alive=" + str(p.alive()))
    print(p.box())
    print(p.scr().split("\n")[-1])
    print(open(P).read())
    p.keys("Escape")
    os.chmod(p.B + "/proj", 0o755)
    clear(P)


CASES["fifo"] = fifo
CASES["symlink"] = symlink
CASES["unreadable"] = unreadable
CASES["readonly"] = readonly

if __name__ == "__main__":
    for c in sys.argv[1:] or CASES:
        CASES[c]()
