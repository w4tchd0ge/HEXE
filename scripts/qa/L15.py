exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s5lib.py")).read())
cols = int(os.environ.get("COLS", "80")); rows = int(os.environ.get("ROWS", "24"))
h = s5boot(rows, cols)
open(J+"/bin/nmap","w").write(r'''#!/bin/bash
[ "$1" = "--version" ] && { echo "Nmap version 7.94SVN ( https://nmap.org )"; exit 0; }
echo "ARGS: $*" >&2
out=""; while [ $# -gt 0 ]; do case "$1" in -oX) out="$2"; shift 2;; *) shift;; esac; done
while IFS= read -r l; do echo "$l"; done < XMLSRC
'''.replace("XMLSRC", ROOT+"/target/qa/fx/real.xml")); os.chmod(J+"/bin/nmap", 0o755)
h.send(b"\x1bJ", 1.0); show(h, 1, rows, "tools")
h.send(b"n", 1.0); show(h, 1, rows, "n form")
h.paste(b"127.0.0.1", .4); h.send(ENTER, 1.0); show(h, 6, 20, "review")
h.send(ENTER, 3.0); show(h, 1, rows, "after run"); print(h.lines()[rows-1])
h.send(ENTER, 1.0); show(h, 11, rows, "results")
h.send(b"\x1b2", .3); to_services(h); show(h,1,rows,"services after nmap job")
h.quit()
