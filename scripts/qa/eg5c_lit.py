#!/usr/bin/env python3
"""Send a literal string with code-point escapes written <hex> (<1b>, <202e>, <200b>, <a> …) to a
harness session.
usage: eg5c_lit.py <sock> '<escaped text>' [--paste]   (--paste: bracketed paste via a tmux buffer)"""
import sys, subprocess, tempfile, os, re
sock = sys.argv[1]
s = re.sub(r"<([0-9a-fA-F]{1,6})>", lambda m: chr(int(m.group(1), 16)), sys.argv[2])
data = s.encode("utf-8", "surrogateescape")
if "--paste" in sys.argv:
    with tempfile.NamedTemporaryFile(delete=False) as f:
        f.write(data)
    subprocess.run(["tmux", "-L", sock, "load-buffer", f.name])
    subprocess.run(["tmux", "-L", sock, "paste-buffer", "-p", "-t", "qa"])
    os.unlink(f.name)
else:
    subprocess.run(["tmux", "-L", sock, "send-keys", "-t", "qa", "-l", s])
