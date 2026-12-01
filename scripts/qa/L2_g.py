exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s5lib.py")).read())
# live ffuf progress. usage: COLS= ROWS= TOTAL=4614 python3 L2_f.py
cols = int(os.environ.get("COLS", "80")); rows = int(os.environ.get("ROWS", "24")); total = os.environ.get("TOTAL", "4614")
PORT = freeport(); srv = serve(PORT)
h = s5boot(rows, cols)
os.symlink('/bin/sleep', J + '/bin/sleep')
open(J + "/bin/ffuf", "w").write(r'''#!/bin/bash
[ "$1" = "-V" ] && { echo "ffuf version: 2.1.0"; exit 0; }
for ((j=1;j<=${NLINES:-60};j++)); do echo "line $j"; done
for ((i=1;i<=60;i++)); do
  if [ $((i%10)) = 0 ]; then echo "[Status: 200, Size: $i, Words: 1] * FUZZ: found$i"; fi
  printf '\033[2K:: Progress: [%d/TOTAL] :: Job [1/1] :: 38 req/sec :: Duration: [0:00:%02d] :: Errors: 0 ::\r' $((i*7)) $i; sleep 1
done
exit 0
'''.replace("TOTAL", total)); os.chmod(J + "/bin/ffuf", 0o755)
nmap_xml(J + "/scan.xml", [(PORT, "http", False)])
to_services(h); import_file(h, J + "/scan.xml")
run_ffuf(h, PORT)
h.send(b"\x1bJ", 1.0); h.pump(2)
for (r, c) in ((15, 60), (8, 20), (3, 10), (80, 300), (24, 80), (60, 200), (24, 80)):
    h.size(r, c); h.pump(1.2)
    print("size", r, c, "alive", h.alive()); show(h, 1, min(r, 14), "%dx%d" % (c, r))
h.send(b"\x1b[3~", .8); h.send(b"y", .5); h.pump(1); show(h, 1, 24, "end")
h.quit()
