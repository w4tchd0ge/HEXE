exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s5lib.py")).read())
# usage: COLS= ROWS= TAB=Proxy N=24 python3 L2_a.py MODE
# MODE: done fail nofile empty kill badjson timeout cancel notinst stderr
cols = int(os.environ.get("COLS", "80")); rows = int(os.environ.get("ROWS", "24")); tab = os.environ.get("TAB", "Target")
mode = sys.argv[1]
PORT = freeport(); srv = serve(PORT)
cfg = "[jobs]\ntimeout_secs = 4\nkill_grace_ms = 300\n" if mode == "timeout" else ""
h = s5boot(rows, cols, cfg_extra=cfg)
secs = 30 if mode in ("timeout", "cancel") else 8
body = r'''#!/bin/bash
[ "$1" = "-V" ] && { echo "ffuf version: 2.1.0"; exit 0; }
out=""; url=""
while [ $# -gt 0 ]; do case "$1" in -o) out="$2"; shift 2 ;; -u) url="$2"; shift 2 ;; *) shift ;; esac; done
for ((i=1;i<=SECS;i++)); do printf '\033[2K:: Progress: [%d/4614] :: Job [1/1] :: 400 req/sec :: Duration: [0:00:%02d] :: Errors: 0 ::\r' $i $i; sleep 1; done
MODE
'''.replace("SECS", str(secs))
ok = 'printf \'{"results":[{"url":"%sadmin","status":200,"length":1}]}\' "${url%FUZZ}" > "$out"'
tail = {"done": ok, "cancel": ok, "timeout": ok, "notinst": ok, "kill": 'kill -9 $$',
        "fail": 'echo "boom" >&2; exit 2', "badjson": 'printf \'{"results":[{"url":"\' > "$out"',
        "nofile": 'exit 0', "empty": 'printf \'{"commandline":"x","results":[]}\' > "$out"', "stderr": ok}[mode]
open(J + "/bin/ffuf", "w").write(body.replace("MODE", tail)); os.chmod(J + "/bin/ffuf", 0o755)
os.symlink('/bin/sleep', J + '/bin/sleep')
nmap_xml(J + "/scan.xml", [(PORT, "http", False)])
to_services(h); import_file(h, J + "/scan.xml")
sel(h, PORT)
h.send(b"\x1bm", .8); h.send(ENTER, .8); h.send(ENTER, 1.0)
if mode == "notinst": os.unlink(J + "/bin/ffuf")
h.send(ENTER, 1.0)
if tab != "Target": h.goto(tab)
show(h, 1, rows, "on tab"); seen = []; t0 = time.time()
for i in range(int(os.environ.get("N", "60"))):
    h.pump(.25)
    if mode == "cancel" and i == 8:
        h.goto("Tools"); h.send(b"\x1b[3~", .8); h.send(b"y", .5)
        if tab != "Tools": h.goto(tab)
    b = h.lines()[rows - 1].strip()
    if not seen or seen[-1][1] != b: seen.append((round(time.time() - t0, 1), b)); print(seen[-1])
how = os.environ.get("HOW", "key")
if how == "key": h.send(b"\x1bJ", 1.0)
elif how == "palette":
    h.send(b"\x10", .3); h.wait("Command palette", 5); h.send(b"Go to Tools", .4); show(h, 1, 8, "palette"); h.send(ENTER, .8)
elif how == "toastclick":
    h.wait("shows it|cancelled|installed|not readable|no output", 40)
    for x, y in h.find(r"M-Sh-J shows it|done|failed|cancelled"):
        if y == rows: h.click(x + 1, y, t=.8); break
show(h, 1, rows, "after M-Sh-J (" + how + ")")
h.quit()
