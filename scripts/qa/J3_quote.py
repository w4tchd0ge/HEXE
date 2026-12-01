#!/usr/bin/env python3
"""J3: run the copied POSIX command lines through real shells with stub
commands (certutil/sudo print argv NUL-separated); the CA path must come
back byte-exact and nothing may execute. usage: J3_quote.py osc.json datadir.txt"""
import json, os, shutil, subprocess, sys

osc = json.load(open(sys.argv[1]))
d = open(sys.argv[2]).read()
want = os.path.join(d, "ca", "hexe-ca-cert.pem")
cwd = os.path.dirname(os.path.abspath(sys.argv[1]))
stubs = ("certutil() { printf '%s\\0' \"$@\"; }\nsudo() { printf '%s\\0' \"$@\"; }\n")
fish_stubs = ("function certutil; printf '%s\\0' $argv; end\n"
              "function sudo; printf '%s\\0' $argv; end\n")
bad = 0
for shell in ("sh", "dash", "bash", "zsh", "fish"):
    if not shutil.which(shell):
        print(shell, "absent")
        continue
    for cmds in osc[:4]:
        script = (fish_stubs if shell == "fish" else stubs) + cmds + "\n"
        if shell == "fish":
            script = script.replace("sudo update-ca-certificates\n", "")
        r = subprocess.run([shell, "-c", script], capture_output=True, cwd=cwd,
                           env={"HOME": "/h", "PATH": os.environ["PATH"]})
        args = [a.decode() for a in r.stdout.split(b"\0")]
        ok = want in args
        print(shell, "OK" if ok else "MISMATCH", r.returncode, r.stderr.decode()[:100].strip())
        bad += not ok
pw = os.path.exists(os.path.join(cwd, "PWNED"))
print("PWNED exists:", pw)
sys.exit(1 if bad or pw else 0)
