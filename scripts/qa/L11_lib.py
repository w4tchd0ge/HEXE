exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L7_lib.py")).read())
import base64, urllib.parse
if os.environ.get("SHORT"): J = os.environ["SHORT"]   # short state dir: long paths make the 80x24 confirm overflow
COOKIE = "sess=CANARYcookie9f3a77b1c2d4"; TOKEN = "Bearer CANARYtoken5e8d2a61f0b3"
LOG = J + "/ffuf.log"; GO = J + "/go"
FAKE = r'''#!/bin/bash
L=@LOG@
[ "$1" = "-V" ] && { echo "ffuf version 2.1.0"; exit 0; }
{ echo "=== RUN pid=$$"; printf 'argv:'; printf ' [%s]' "$@"; echo; echo "env:"; /usr/bin/env; } >> $L
PATH=/usr/bin:/bin
rq=""; out=""
while [ $# -gt 0 ]; do case "$1" in -request) rq="$2"; shift 2;; -o) out="$2"; shift 2;; *) shift;; esac; done
if [ -n "$rq" ]; then echo "reqfile=$rq mode=$(stat -c %a "$rq")" >> $L; echo "--- reqfile:" >> $L; cat "$rq" >> $L; echo "--- end" >> $L; echo "dir=$(ls -la "$(dirname "$rq")")" >> $L; fi
echo "cmdline: $(tr '\0' ' ' < /proc/$$/cmdline)" >> $L
for i in $(seq 1 300); do [ -e @GO@ ] && break; sleep 0.1; done
[ -n "$out" ] && printf '{"commandline":"x","results":[]}' > "$out"
echo "=== END" >> $L
'''.replace("@LOG@", LOG).replace("@GO@", GO)


def install_fake():
    p = J + "/bin/ffuf"; open(p, "w").write(FAKE); os.chmod(p, 0o755)


def seed(h, PORT, host="localhost"):
    for path in ("/account", "/api/x"):
        curl(h, "http://%s:%d%s" % (host, PORT, path), "Cookie: " + COOKIE, "Authorization: " + TOKEN)
    h.pump(1)


def forms():
    out = []
    for s in (COOKIE.split("=")[1], TOKEN.split()[1]):
        b = s.encode(); out += [s, base64.b64encode(b).decode()[:20], urllib.parse.quote(s), b.hex()]
    return out


def open_confirm(h, PORT):
    to_services(h); import_file(h, J + "/scan.xml"); sel(h, PORT)
    h.send(b"\x1bm", .8); h.send(ENTER, .8); h.send(ENTER, 1.0)
