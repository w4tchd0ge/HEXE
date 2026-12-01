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
h.pump(4); show(h, 1, rows, "Target tab, running")
h.send(b"\x1bJ", 1.0); h.pump(3); show(h, 1, rows, "Jobs, running (follow)")
# tail form
for k in range(2):
    h.pump(5); print("row4:", h.lines()[3]); print("bar:", [l for l in h.lines() if "#1 ffuf" in l])
# scroll back one step with arrow up in the lower pane (focus it first by clicking)
h.click(10, rows - 3, t=.4)
before = [l for l in h.lines()[12:rows - 1]]
h.send(b"\x1b[A", .5); a1 = [l for l in h.lines()[12:rows - 1]]
h.send(b"\x1b[A", .5); a2 = [l for l in h.lines()[12:rows - 1]]
show(h, 12, rows, "after 2x up")
print("-- before"); print("\n".join(before)); print("-- after1"); print("\n".join(a1)); print("-- after2"); print("\n".join(a2))
h.send(b"\x1b[B\x1b[B", .5); show(h, 12, rows, "back down")
h.pump(2)
h.send(b"\x1b[3~", .8); h.send(b"y", .5)
h.quit()
