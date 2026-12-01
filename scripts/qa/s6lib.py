#!/usr/bin/env python3
"""S6 (credential store) QA helpers on top of s5lib. Fake nxc only; PATH is J/bin; keychain is memory/none; no D-Bus."""
import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "s5lib.py")).read())
for _k in ("DBUS_SESSION_BUS_ADDRESS", "DBUS_SYSTEM_BUS_ADDRESS"): os.environ.pop(_k, None)
CANARY = "CaNaRy-Zx9-s3cr3t"
FAKE_NXC = r'''#!/bin/sh
if [ "$1" = "--version" ]; then echo "nxc 1.0.0"; exit 0; fi
echo "FAKE-NXC argv: $*"
echo "FAKE-NXC env-secret: ${NXC_SECRET:-<unset>}"
prev=""
for a; do
  if [ -n "$prev" ] && [ -f "$a" ]; then echo "FAKE-NXC file $a mode=$(stat -c %a "$a")"; echo "FAKE-NXC file-contents: $(cat "$a")"; echo "$a" >> "$(dirname "$0")/../nxc.log"; fi
  prev="$a"
done
D="$(dirname "$0")/.."
{ echo "ARGV: $*"; echo "ENV: ${NXC_SECRET:-}"; for a; do [ -f "$a" ] && { echo "FILE $a:"; cat "$a"; }; done; } >> "$D/received.txt"
if [ -f "$D/echoforms" ]; then
  SEC="${NXC_SECRET:-}"; for a; do [ -f "$a" ] && SEC="$(cat "$a")"; done
  [ -z "$SEC" ] && for a; do case "$a" in CaNa*) SEC="$a";; esac; done
  echo "FORM-b64: $(printf %s "$SEC" | base64)"
  echo "FORM-hex: $(printf %s "$SEC" | od -An -tx1 | tr -d ' \n')"
  echo "FORM-pct: $(printf %s "$SEC" | od -An -tx1 | tr -d '\n' | sed 's/ /%/g')"
  echo "FORM-basic: $(printf 'alice:%s' "$SEC" | base64)"
  echo "FORM-url: http://alice:${SEC}@127.0.0.1/"
  echo "FORM-split: ${SEC%%-*}-"
  echo "FORM-split2: ${SEC#*-}"
fi
echo "FAKE-NXC pid=$$"
if [ -f "$(dirname "$0")/sleepnow" ]; then sleep 60; fi
exit 0
'''
ACTIONS = '''
[[actions]]
id = "t.file"
label = "nxc: file login"
tool = "nxc"
class = "active"
match = { port = [445] }
args = ["smb", "{ip}", "-u", "{creds.user}", "-p", "{creds.file}"]
output = "lines"

[[actions]]
id = "t.env"
label = "nxc: env login"
tool = "nxc"
class = "active"
match = { port = [445] }
args = ["smb", "{ip}", "-u", "{creds.user}"]
secret_env = "NXC_SECRET"
output = "lines"

[[actions]]
id = "t.argv"
label = "nxc: argv login"
tool = "nxc"
class = "active"
match = { port = [445] }
args = ["smb", "{ip}", "-u", "{creds.user}", "-p", "{creds.password}"]
secret_in_argv = true
output = "lines"
'''


def s6boot(rows=24, cols=80, kc="memory", extra_env=None, cfg_extra=ACTIONS, fakes=True, keep=False):
    ev = dict(HEXE_KEYCHAIN=kc, XDG_RUNTIME_DIR=J + "/tmp", FAKE_NXC_LOG=J + "/nxc.log")
    ev.update(extra_env or {})
    if not keep:
        h = s5boot(rows, cols, cfg_extra=cfg_extra, env=ev)
    else:
        h = H(rows, cols, env=ev)
        h.port = int(re.search(r"127.0.0.1:(\d+)", open(cfgpath()).read()).group(1))
    if fakes and not keep:
        open(J + "/bin/nxc", "w").write(FAKE_NXC); os.chmod(J + "/bin/nxc", 0o755)
    for t in ("cat", "stat", "dirname", "sleep", "ls", "head", "base64", "od", "tr", "sed", "printf"):
        if not os.path.exists(J + "/bin/" + t) and os.path.exists("/usr/bin/" + t): os.symlink("/usr/bin/" + t, J + "/bin/" + t)
    r = subprocess.run(["/bin/sh", "-c", "command -v nxc nmap ffuf"], env={"PATH": J + "/bin"}, capture_output=True, text=True)
    for l in r.stdout.split(): assert l.startswith(J + "/bin/"), l
    return h


def to_creds(h):
    h.goto("Target")
    for x, y in h.find(r"Credentials"):
        if y <= 3: h.click(x + 2, y, t=.6); return True
    return False


def fill(h, label=None, kind=0, user=None, domain=None, hosts=None, secret=None, keyfile=None, save=True, t=.3):
    """In an open Add form (focus on Label): type fields via Tab. kind = number of Right presses."""
    def ty(v):
        if v: h.send(v.encode() if isinstance(v, str) else v, t)
    ty(label); h.send(b"\t", t)
    for _ in range(kind): h.send(b"\x1b[C", t)
    h.send(b"\t", t); ty(user); h.send(b"\t", t); ty(domain)
    if kind == 3: h.send(b"\t", t); ty(keyfile)
    h.send(b"\t", t); ty(hosts); h.send(b"\t", t)
    if secret: h.paste(secret, t)
    if save: h.send(b"\r", .8)


def setup_creds(h):
    to_creds(h)
    h.send(b"a", .5); fill(h, label="alice-pw", user="alice", domain="CORP", hosts="127.0.0.1", secret=CANARY)
    h.send(b"a", .5); fill(h, label="other-pw", user="bob", secret="OTHER-" + CANARY)
    h.send(b"a", .5); fill(h, label="tok", kind=2, secret="TOK-" + CANARY)


def open_run(h, action_idx, cred_idx=0, port=445):
    """Services -> select port -> Alt+M -> Run -> action row (0-based among rows) -> Enter -> cred row."""
    to_services(h); sel(h, port)
    h.send(b"\x1bm", .8); h.send(ENTER, .6)
    for _ in range(action_idx): h.send(DOWN, .12)
    h.send(ENTER, .6)
    for _ in range(cred_idx): h.send(DOWN, .12)
    h.send(ENTER, .8)
