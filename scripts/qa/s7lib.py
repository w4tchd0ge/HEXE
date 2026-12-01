#!/usr/bin/env python3
"""S7 (SMB actions via nxc) QA helpers on top of s6lib. Fake nxc only; PATH is
J/bin; keychain is memory/none; no D-Bus; nothing ever connects anywhere
(192.0.2.0/24 documentation addresses only, or 127.0.0.1)."""
import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "s6lib.py")).read())

SMB_CANARY = "SMB-CaNaRy-pw-7f3e9"
NTLM_CANARY = "C0FFEE00C0FFEE00C0FFEE00C0FFEEAB"  # 32 hex digits: a valid-looking NT hash

# Fake nxc tailored to the real nxc.rs parser's expected prefix format
# `SMB <host> <port> <name> <msg>`. Mirrors crates/hexe-core/tests/s7_smb.rs's
# FAKE_NXC plus hostile-output switches via files dropped next to the binary:
#   J/bin/../nonzero   -> exit 3 after printing
#   J/bin/../hang      -> sleep forever (for cancel/kill tests)
#   J/bin/../huge      -> print ~50MB of SMB lines
#   J/bin/../binary    -> print raw non-UTF-8 bytes mixed with SMB lines
#   J/bin/../malformed -> print garbage/odd-column lines mixed with good ones
#   J/bin/../ansi      -> heavy ANSI/OSC escapes in every field
FAKE_NXC = r'''#!/bin/sh
D="$(dirname "$0")/.."
case "$*" in *''' + SMB_CANARY + r'''*) echo "LEAKED-IN-ARGV: $*" ;; esac
case "$*" in *''' + NTLM_CANARY + r'''*) echo "LEAKED-IN-ARGV: $*" ;; esac
echo "$*" >> "$D/argv.log"
if [ -f "$1" ] 2>/dev/null; then :; fi
if [ "$1" = "--version" ]; then echo "nxc 1.2.0"; exit 0; fi
ip="$2"; port=445; user=""; pfile=""; hfile=""; shares=0; haveu=0; domain=""
shift 2
while [ $# -gt 0 ]; do
  case "$1" in
    --port) port="$2"; shift 2 ;;
    -u) user="$2"; haveu=1; shift 2 ;;
    -p) pfile="$2"; shift 2 ;;
    -H) hfile="$2"; shift 2 ;;
    -d) domain="$2"; shift 2 ;;
    --shares) shares=1; shift ;;
    --gen-relay-list) shift 2 ;;
    *) shift ;;
  esac
done
P="SMB         $ip      $port    FS01             "
if [ -f "$D/hang" ]; then
  echo "${P}[*] hanging now"
  sleep 3600
fi
if [ -f "$D/huge" ]; then
  i=0
  while [ $i -lt 400000 ]; do
    echo "${P}[*] filler line number $i padding padding padding padding"
    i=$((i+1))
  done
fi
if [ -f "$D/binary" ]; then
  printf '%s[*] before binary\n' "$P"
  printf '\xff\xfe\x00\x01\xfd garbage \x80\x81\n'
  printf '%s[*] after binary (name:Q) (signing:True)\n' "$P"
fi
if [ -f "$D/malformed" ]; then
  echo "not an smb line at all"
  echo "SMB tooshort"
  echo "SMB 999.999.999.999 445 X [*] bad ip (name:BADIP)"
  echo "SMB $ip notaport X [*] bad port (name:BADPORT)"
  printf '%s[*] ok line after garbage (name:OKAY) (signing:True)\n' "$P"
fi
if [ -f "$D/ansi" ]; then
  printf '%s\033[31m[*]\033[0m \033]52;c;aGk=\007Weird\x1bOS\x07 (name:\033[1mF\033[0mS) (domain:d\x01om) (signing:True) (SMBv1:False)\n' "$P"
fi
printf '%s\033[1;34m[*]\033[0m Windows Server 2016 Standard 14393 x64 (name:FS01) (domain:corp.example) (signing:False) (SMBv1:True)\n' "$P"
if [ "$haveu" = 1 ]; then
  if [ -n "$pfile" ] && [ -f "$pfile" ]; then
    secret=$(cat "$pfile")
    mode=$(stat -c %a "$pfile" 2>/dev/null || echo 600)
    [ "$mode" = 600 ] || echo "BAD-MODE $mode"
    [ "$secret" = "''' + SMB_CANARY + r'''" ] || echo "WRONG-SECRET got=$secret"
    printf '%s[+] %s\\%s:%s (Pwn3d!)\n' "$P" "$domain" "$user" "$secret"
    echo "debug-pct: $(printf %s "$secret" | od -An -tx1 | tr -d ' \n' | sed 's/\(..\)/%\1/g')"
    echo "debug-b64: $(printf %s "$secret" | base64)"
    echo "debug-hex: $(printf %s "$secret" | od -An -tx1 | tr -d ' \n')"
  elif [ -n "$hfile" ] && [ -f "$hfile" ]; then
    secret=$(cat "$hfile")
    [ "$secret" = "''' + NTLM_CANARY + r'''" ] || echo "WRONG-HASH got=$secret"
    printf '%s[+] %s\\%s:%s (Pwn3d!)\n' "$P" "$domain" "$user" "$secret"
  elif [ "$user" = "" ]; then
    printf '%s[+] corp.example\\: \n' "$P"
  else
    printf '%s[+] corp.example\\%s: (Guest)\n' "$P" "$user"
  fi
fi
if [ "$shares" = 1 ]; then
  printf '%s[*] Enumerated shares\n' "$P"
  printf '%sShare           Permissions     Remark\n' "$P"
  printf '%s-----           -----------     ------\n' "$P"
  printf '%sIPC$            READ            Remote IPC\n' "$P"
  printf '%sPublic          READ,WRITE      \033]52;c;aGk=\007Team\n' "$P"
fi
if [ -f "$D/nonzero" ]; then
  echo "nxc: fatal error (fake)" >&2
  exit 3
fi
exit 0
'''


def s7boot(rows=40, cols=130, kc="memory", extra_env=None, keep=False, scope=None):
    ev = dict(HEXE_KEYCHAIN=kc, XDG_RUNTIME_DIR=J + "/tmp")
    ev.update(extra_env or {})
    kwargs = {} if scope is None else {"scope": scope}
    h = s5boot(rows, cols, env=ev, **kwargs) if not keep else H(rows, cols, env=ev)
    open(J + "/bin/nxc", "w").write(FAKE_NXC); os.chmod(J + "/bin/nxc", 0o755)
    for t in ("cat", "stat", "dirname", "sleep", "base64", "od", "tr", "sed", "printf"):
        if not os.path.exists(J + "/bin/" + t) and os.path.exists("/usr/bin/" + t):
            os.symlink("/usr/bin/" + t, J + "/bin/" + t)
    r = subprocess.run(["/bin/sh", "-c", "command -v nxc nmap ffuf sslscan"], env={"PATH": J + "/bin"}, capture_output=True, text=True)
    for l in r.stdout.split():
        assert l.startswith(J + "/bin/"), l
    return h


def smb_scan_xml(path):
    nmap_xml(path, [(445, "microsoft-ds", False), (139, "netbios-ssn", False), (80, "http", False)])


def run_menu_find(h, label):
    """Open the Run submenu on the currently selected row and click `label`."""
    h.send(b"\x1bm", .7); h.send(ENTER, .6)
    for x, y in h.find(re.escape(label)):
        h.click(x + 1, y, t=.6); return True
    h.send(b"\x1b", .3)
    return False
