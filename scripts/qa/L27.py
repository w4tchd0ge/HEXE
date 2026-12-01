exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s5lib.py")).read())
PORT = freeport(); srv = serve(PORT)
h = s5boot(24, 100)
open(J+"/bin/ffuf","w").write('#!/bin/bash\n[ "$1" = "-V" ] && { echo ffuf version: 2.1.0; exit 0; }\nwhile [ $# -gt 0 ]; do case "$1" in -o) out="$2"; shift 2;; -u) url="$2"; shift 2;; *) shift;; esac; done\nsleep 12\nif [ "$MODE" = fail ]; then echo oops >&2; exit 2; fi\nprintf \'{"results":[{"url":"%sadmin","status":200,"length":1}]}\' "${url%FUZZ}" > "$out"\n'.replace('$MODE','FAILMODE'))
os.chmod(J+"/bin/ffuf",0o755)
os.symlink('/bin/sleep', J + '/bin/sleep')
nmap_xml(J + "/scan.xml", [(PORT, "http", False)])
to_services(h); import_file(h, J + "/scan.xml")
run_ffuf(h, PORT)
seen=[]
for i in range(70):
    h.pump(.25); b=h.lines()[23].strip()[:100]
    if not seen or seen[-1]!=b: seen.append(b); print(i*.25, b)
h.quit()
