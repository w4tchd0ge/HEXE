import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "s5lib.py")).read())
cols = int(os.environ.get("COLS", "80")); rows = int(os.environ.get("ROWS", "24"))


def boot(cfg_extra="", scope='[[include]]\nhost = "127.0.0.1"\n[[include]]\nhost = "localhost"\n', hostname="localhost", ports=None, extra_hosts="", nmap=True, port=None):
    """Fresh state, one http service on 127.0.0.1 (name `hostname`) imported and selected, recording fake ffuf. Returns h; PORT is global."""
    global PORT
    PORT = port or freeport()
    fresh(); os.makedirs(J + "/data/projects/default", exist_ok=True)
    if scope is not None: open(J + "/data/projects/default/scope.toml", "w").write(scope)
    p = freeport()
    write_cfg('[proxy]\nlisten = "127.0.0.1:%d"\n%s' % (p, cfg_extra))
    open(J + "/bin/ffuf", "w").write('#!/bin/bash\n[ "$1" = "-V" ] && { echo "ffuf version 2.1.0"; exit 0; }\nprintf "%s\\n" "$@" > ' + J + '/ffuf.argv\nout=""; url=""\nwhile [ $# -gt 0 ]; do case "$1" in -o) out="$2"; shift 2;; -u) url="$2"; shift 2;; *) shift;; esac; done\necho "fake ffuf: $url"\nprintf \'{"commandline":"x","results":[]}\' > "$out"\n')
    os.chmod(J + "/bin/ffuf", 0o755)
    if nmap: install_nmap()
    h = H(rows, cols, extra=("--project", "default"))
    ps = [(PORT, "http", False)] if ports is None else ports
    nmap_xml(J + "/scan.xml", ps, extra_hosts)
    s = open(J + "/scan.xml").read().replace('name="localhost" type="user"', hostname if hostname.startswith("name=") else 'name="%s" type="user"' % hostname)
    open(J + "/scan.xml", "w").write(s)
    to_services(h); import_file(h, J + "/scan.xml"); sel(h, PORT)
    return h


def run_menu(h, n=0):
    """Open Run submenu (Alt+M, Enter) and move to item n."""
    h.send(b"\x1bm", .8); h.send(ENTER, .8)
    for _ in range(n): h.send(DOWN, .15)


def scr(h, label="", a=3, b=None):
    show(h, a, b or rows, label)


def install_nmap():
    """Fake nmap: records argv (J/nmap.argv) except for the version probe, prints an empty scan."""
    open(J + "/bin/nmap", "w").write('#!/bin/bash\ncase "$1" in -V|--version) echo "Nmap version 7.94SVN ( https://nmap.org )"; exit 0;; esac\nprintf "%s\\n" "$@" > ' + J + '/nmap.argv\necho "<nmaprun></nmaprun>"\n')
    os.chmod(J + "/bin/nmap", 0o755)
