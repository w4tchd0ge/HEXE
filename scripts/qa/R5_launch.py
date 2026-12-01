#!/usr/bin/env python3
"""Replicates hexe's chromium launch (bwrap + sh fd shuffle + --remote-debugging-pipe) to see Chromium's own stderr. argv: profile_dir [extra chromium flags...]"""
import subprocess, sys, time
prof = sys.argv[1]
extra = sys.argv[2:]
cmd = ["bwrap", "--dev-bind", "/", "/", "--unshare-user-try", "--unshare-net", "--die-with-parent", "--",
       "/bin/sh", "-c", 'exec "$@" 3<&0 4>&1 0</dev/null 1>&2', "hexe-chromium",
       "chromium", "--headless=new", "--remote-debugging-pipe", "--no-first-run", "--disable-gpu", "--user-data-dir=" + prof, *extra, "about:blank"]
p = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
p.stdin.write(b'{"id":1,"method":"Browser.getVersion"}\0'); p.stdin.flush()
time.sleep(4)
print("alive:", p.poll() is None)
p.kill()
print("stdout:", p.stdout.read(400)); print("stderr:", p.stderr.read(1500).decode("replace"))
