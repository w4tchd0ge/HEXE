#!/usr/bin/env python3
"""S5 QA helpers on top of j5lib: nmap XML for 127.0.0.1 only, scope, wordlist, Services view."""
import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "j5lib.py")).read())
ENTER, DOWN, UP = b"\r", b"\x1b[B", b"\x1b[A"


def nmap_xml(path, ports, extra_hosts=""):
    """ports: list of (port, name, tunnel_ssl)."""
    ps = "".join('<port protocol="tcp" portid="%d"><state state="open" reason="syn-ack"/><service name="%s" product="py" %smethod="probed" conf="10"/></port>\n' % (p, n, 'tunnel="ssl" ' if t else "") for p, n, t in ports)
    open(path, "w").write('<?xml version="1.0"?>\n<nmaprun scanner="nmap" args="nmap -sV 127.0.0.1" start="1793527200" version="7.94" xmloutputversion="1.05">\n'
        '<host><status state="up" reason="user-set"/><address addr="127.0.0.1" addrtype="ipv4"/><hostnames><hostname name="localhost" type="user"/></hostnames><ports>\n%s</ports></host>\n%s</nmaprun>\n' % (ps, extra_hosts))


def s5boot(rows=40, cols=120, scope='[[include]]\nhost = "127.0.0.1"\n\n[[include]]\nhost = "localhost"\n', cfg_extra="", env=None):
    fresh()
    os.makedirs(J + "/data/projects/default", exist_ok=True)
    if scope is not None: open(J + "/data/projects/default/scope.toml", "w").write(scope)
    open(J + "/wl.txt", "w").write("a\nb\n")
    p = freeport()
    write_cfg('[startup]\nwalkthrough_seen = true\n[proxy]\nlisten = "127.0.0.1:%d"\n[wordlists]\ncommon = "%s/wl.txt"\nraft-small-directories = "%s/wl.txt"\n%s' % (p, J, J, cfg_extra))
    # keep the real tools out: PATH is J/bin only (fakes), verified in fresh()
    h = H(rows, cols, extra=("--project", "default"), env=env); h.port = p   # --project skips the startup picker
    return h


def to_services(h):
    h.goto("Target")   # Alt+1..9 have no default bindings any more: palette instead
    for x, y in h.find(r"Services"):
        if y == 2: h.click(x + 2, y, t=.6); break


def import_file(h, path):
    h.send(b"i", .5); h.paste(path.encode(), .3); h.send(ENTER, 1.5)


def show(h, a=1, b=40, label=""):
    print("--- SCREEN", label)
    for i, l in enumerate(h.lines()):
        if a <= i + 1 <= b and l.strip(): print("%2d %s" % (i + 1, l))


def sel(h, port):
    """Select the service row containing the port by clicking it."""
    for x, y in h.find(r"\b%d\b" % port):
        if y > 3: h.click(x, y, t=.5); return True
    return False


def fake_ffuf_json(results_json, base=None):
    """Install a fake ffuf (bash builtins only) writing results_json with @BASE@ replaced by the -u base."""
    body = """#!/bin/bash
out=""; url=""
while [ $# -gt 0 ]; do
  case "$1" in -o) out="$2"; shift 2 ;; -u) url="$2"; shift 2 ;; *) shift ;; esac
done
base="${url%FUZZ}"
echo "fake ffuf: $url"
J='@JSON@'
printf '%s' "${J//@BASE@/$base}" > "$out"
""".replace("@JSON@", results_json.replace("'", "'\\''"))
    if base:   # bake the base in (bash substitution on a big string is very slow)
        body = body.replace('printf \'%s\' "${J//@BASE@/$base}" > "$out"', 'printf \'%s\' "$J" > "$out"').replace("@BASE@", base)
    p = J + "/bin/ffuf"
    open(p, "w").write(body); os.chmod(p, 0o755)


def run_ffuf(h, port):
    sel(h, port)
    h.send(b"\x1bm", .8); h.send(ENTER, .8); h.send(ENTER, 1.0); h.send(ENTER, 3.0)


def _goto(self, name):
    """Switch tool through the palette ("Go to <name>"); Alt+1..9 are unbound by default."""
    self.send(b"\x10", .2); self.wait("Command palette", 5); self.send(("Go to " + name).encode(), .3)
    self.wait("Go to " + re.escape(name), 5); self.send(b"\r", .3); self.pump(.4)
H.goto = _goto
