exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s5lib.py")).read())
cols = int(os.environ.get("COLS", "80")); rows = int(os.environ.get("ROWS", "24"))
PORT = freeport(); srv = serve(PORT)
h = s5boot(rows, cols)
mode = sys.argv[1]
body = r'''#!/bin/bash
[ "$1" = "-V" ] && { echo "ffuf version: 2.1.0"; exit 0; }
out=""; url=""
while [ $# -gt 0 ]; do case "$1" in -o) out="$2"; shift 2 ;; -u) url="$2"; shift 2 ;; *) shift ;; esac; done
printf '\n        /\\\\\\\\\\\\\\\\ \n       v2.1.0-dev\n________________________________________________\n :: URL : %s\n________________________________________________\n\n' "$url"
for ((i=1;i<=SECS;i++)); do printf '\033[2K:: Progress: [%d/4614] :: Job [1/1] :: 400 req/sec :: Duration: [0:00:%02d] :: Errors: 0 ::\r' $i $i; sleep 1; done
MODE
'''
body = body.replace("SECS", "40" if mode in ("slow", "kill") else "2")
tail = {"slow": 'printf \'{"results":[{"url":"%sadmin","status":200,"length":1}]}\' "${url%FUZZ}" > "$out"',
        "kill": 'kill -9 $$',
        "fail": 'echo "Encountered error(s): 1 errors occured." >&2; echo "\\t* open /nonexistent/wl.txt: no such file or directory" >&2; exit 2',
        "badjson": 'printf \'{"results":[{"url":"\' > "$out"',
        "nofile": 'exit 0',
        "empty": 'printf \'{"commandline":"x","results":[]}\' > "$out"',
        "stderr": 'echo "[WARN] Caught keyboard interrupt (Ctrl-C)" >&2; printf \'{"results":[{"url":"%sadmin","status":200,"length":1}]}\' "${url%FUZZ}" > "$out"; exit 130'}[mode]
open(J + "/bin/ffuf", "w").write(body.replace("MODE", tail)); os.chmod(J + "/bin/ffuf", 0o755)
os.symlink('/bin/sleep', J + '/bin/sleep')
nmap_xml(J + "/scan.xml", [(PORT, "http", False)])
to_services(h); import_file(h, J + "/scan.xml")
run_ffuf(h, PORT); show(h,1,rows,"post-run")
h.pump(3); print("bar:", h.lines()[rows-1])
h.send(b"\x1bJ", 1.0); show(h, 1, rows, "jobs running")
if mode in ("slow",):
    h.send(b"\x1b[3~", .8); h.send(b"y", 0.5)
    for i in range(5): h.pump(1); print(i, h.lines()[3][:70], "|", h.lines()[23][:80])
    show(h,12,23,"out")
    h.send(b"r", 1.0); show(h, 5, 20, "r again"); 
else:
    h.pump(6 if mode != "kill" else 2); show(h, 1, rows, "jobs end"); print(h.lines()[rows-1])
    h.send(ENTER, 1.0); show(h, 11, rows, "enter")
h.quit()
