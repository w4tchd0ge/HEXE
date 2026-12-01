import socket, struct, subprocess, sys, threading, time, zlib

HEXE = sys.argv[1]
MODE = sys.argv[2] if len(sys.argv) > 2 else "direct"

srv = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
srv.bind(("127.0.0.1", 0))
srv.listen(16); srv.settimeout(0.2)
host, port = srv.getsockname()
sink = f"{host}:{port}"
hits = [0]; stop = [False]
def watch():
    while not stop[0]:
        try:
            c, _ = srv.accept(); hits[0] += 1; c.close()
        except socket.timeout:
            pass
        except OSError:
            break
t = threading.Thread(target=watch); t.start()

raw = (b"BT /F1 18 Tf 30 150 Td (bomb) Tj ET\n" + b"0 0 1 rg 10 10 50 50 re f\n" * 20000)
comp = zlib.compress(raw, 9)
objs = [
 (f"<< /Type /Catalog /Pages 2 0 R /OpenAction << /S /URI /URI (http://{sink}/open) >> "
  f"/AA << /O << /S /JavaScript /JS (app.launchURL\\(\"http://{sink}/js\"\\)) >> >> "
  f"/URI << /Base (http://{sink}/base) >> "
  f"/Names << /EmbeddedFiles << /Names [(f) 6 0 R] >> >> >>").encode(),
 b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
 (f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200000 200000] "
  f"/Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R "
  f"/Annots [ << /Type /Annot /Subtype /Link /Rect [0 0 100 100] "
  f"/A << /S /Launch /F (http://{sink}/launch) >> >> "
  f"<< /Subtype /Link /A << /S /GoToR /F (http://{sink}/gotor) >> >> ] >>").encode(),
 b"<< /Length %d /Filter /FlateDecode >>\nstream\n" % len(comp) + comp + b"\nendstream",
 b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
 (f"<< /Type /Filespec /F (http://{sink}/file) /EF << /F 7 0 R >> >>").encode(),
 b"<< /Length 4 >>\nstream\nbody\nendstream",
]
out = b"%PDF-1.7\n"; offs = []
for i, b in enumerate(objs):
    offs.append(len(out)); out += b"%d 0 obj\n" % (i + 1) + b + b"\nendobj\n"
xref = len(out); out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objs) + 1)
for o in offs: out += b"%010d 00000 n \n" % o
out += b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF" % (len(objs) + 1, xref)
pdf = out

MAX_SIDE = 2048; MAX_TOTAL = 16 * 1024 * 1024
req = b"HPDF" + bytes([1]) + struct.pack("<IIII", 5, 200, MAX_TOTAL, MAX_SIDE) + struct.pack("<I", len(pdf)) + pdf

if MODE == "bwrap":
    argv = ["bwrap", "--dev-bind", "/", "/", "--unshare-user-try", "--unshare-net",
            "--die-with-parent", "--", HEXE, "--render-worker", "pdf"]
else:
    argv = [HEXE, "--render-worker", "pdf"]

t0 = time.time()
p = subprocess.run(argv, input=req, stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=40)
dt = time.time() - t0
resp = p.stdout

ok = False; w = h = pr = pt = 0; err = ""
if len(resp) >= 6 and resp[:4] == b"HPDR" and resp[4] == 1:
    st = resp[5]
    if st == 0:
        pr, pt, w, h = struct.unpack("<IIII", resp[6:22])
        ok = resp[26:28] == b"\x89P"
    else:
        mlen = struct.unpack("<I", resp[6:10])[0]; err = resp[10:10 + mlen].decode("utf8", "replace")

time.sleep(0.5)
stop[0] = True; srv.close(); t.join()
print(f"MODE={MODE} elapsed={dt:.2f}s status={'ok' if ok else ('err:' + err if err else 'bad/empty ' + repr(resp[:16]))}")
print(f"  pages_rendered={pr} pages_total={pt} width={w} height={h} (caps side<={MAX_SIDE} total<={MAX_TOTAL})")
print(f"  SINK_HITS={hits[0]} worker_exit={p.returncode}")
print(f"  within_caps={w <= MAX_SIDE and h <= 16384 and dt < 40} zero_egress={hits[0] == 0}")
sys.exit(0 if hits[0] == 0 else 1)
