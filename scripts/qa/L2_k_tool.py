#!/usr/bin/python3
# fake nxc for L2_k.py: prints the credential split by every kind of control/format sequence.
import sys, os, time
if len(sys.argv) > 1 and sys.argv[1] == "--version": print("nxc 1.0.0"); sys.exit(0)
sec = ""
for a in sys.argv[1:]:
    if os.path.isfile(a): sec = open(a).read().strip()
S = sec.encode()
out = sys.stdout.buffer
def w(b, delay=0):
    out.write(b); out.flush()
    if delay: time.sleep(delay)
U = lambda c: c.encode()
SEPS = {
 "osc-bel": b"\x1b]0;x\x07", "osc-st": b"\x1b]8;;http://x\x1b\\", "dcs": b"\x1bPq#0;2;0;0;0\x1b\\", "apc": b"\x1b_Gi=1;x\x1b\\",
 "pm": b"\x1b^x\x1b\\", "sos": b"\x1bXx\x1b\\", "charset": b"\x1b(B", "nul": b"\x00", "bs": b"\x08", "cr": b"\r", "del": b"\x7f",
 "c1-csi-utf8": b"\xc2\x9b31m", "c1-csi-8bit": b"\x9b31m", "c1-osc-utf8": b"\xc2\x9d0;x\xc2\x9c", "c1-nel": b"\xc2\x85",
 "zwsp": U("​"), "zwj": U("‍"), "zwnj": U("‌"), "bom": U("﻿"), "lrm": U("‎"), "rlo": U("‮"),
 "lri": U("⁦"), "shy": U("­"), "wj": U("⁠"), "csi-col": b"\x1b[31m", "csi-reset": b"\x1b[0m",
 "csi-mix": b"\x1b[1;38;5;196m", "esc-lone": b"\x1b", "bel": b"\x07", "tab": b"\t",
 "combo1": b"\x1b]0;x\x07\x00\x08\xe2\x80\x8b\x1b[31m", "combo2": b"\x1b(B\xe2\x80\xae\x1bPq\x1b\\\xef\xbb\xbf\xc2\x9b0m",
 "combo3": b"\x08\x08\x7f\x1b[2K\r\x1b[0m\xe2\x80\x8d",
}
for name, sep in SEPS.items():
    n = name.encode()
    for k in (1, 4, 9, 14):
        w(b"A[" + n + b"] pre " + S[:k] + sep + S[k:] + b" post\n")
    w(b"B[" + n + b"] pre " + S[:6], .1); w(sep, .1); w(S[6:] + b" post\n")
    w(b"C[" + n + b"] 50%\r" + S[:5] + sep, .1); w(S[5:] + b" 100%\n")
    w(b"D[" + n + b"] " + sep.join(S[i:i+1] for i in range(len(S))) + b"\n")

for c in range(0x80, 0xA0):
    for k in (1, 7, 15):
        w(b"F[c1-%02x] " % c + S[:k] + bytes([c]) + S[k:] + b" post\n")
for nm, sep in (("8bit-csi", b"\x9b1;31m"), ("8bit-osc-st", b"\x9d0;x\x9c"), ("8bit-osc-bel", b"\x9d0;x\x07"), ("8bit-dcs-st", b"\x90q#0\x9c"),
                ("8bit-apc", b"\x9fGx\x9c"), ("8bit-pm", b"\x9ex\x9c"), ("8bit-sos", b"\x98x\x9c"), ("8bit-ss3", b"\x8fA"), ("8bit-unterminated-osc", b"\x9d0;x")):
    for k in (1, 6, 12):
        w(b"G[" + nm.encode() + b"] " + S[:k] + sep + S[k:] + b" post\n")
    w(b"G2[" + nm.encode() + b"] " + S[:6], .1); w(sep, .1); w(S[6:] + b" post\n")
for c in range(0x20, 0x7f):
    ch = bytes([c])
    for k in (1, 8):
        w(b"H[%02x] " % c + S[:k] + b"\x1b" + ch + S[k:] + b" post\n")
for k in range(1, len(S)):
    w(b"I[esc-next %d] " % k + S[:k] + b"\x1b" + S[k:] + b" post\n")
    w(b"I2[esc-eat %d] " % k + S[:k] + b"\x1b" + S[k:k+1] + S[k:] + b" post\n")
for nm, sep in (("ff", b"\xff"), ("c3-trunc", b"\xc3"), ("surrogate", b"\xed\xa0\x80"), ("overlong", b"\xc0\xaf"), ("e2-trunc", b"\xe2\x80"), ("f5", b"\xf5\x80"), ("seq", b"\xff\xfe\x80\xc3")):
    for k in (1, 5, 10, 15):
        w(b"J[" + nm.encode() + b"] " + S[:k] + sep + S[k:] + b" post\n")
    w(b"J2[" + nm.encode() + b"] " + S[:6], .1); w(sep, .1); w(S[6:] + b" post\n")
w(b"K lone 9b " + S[:5] + b"\x9b" + S[5:] + b" tail\n")
w(b"E plain " + S + b" end\n")
w(b"E2 prefixed x" + S + b"y\n")
w(b"E3 tail " + S[:7] + b"\x1b]0;x\x07" + S[7:] + b"\n")
big = os.environ.get("BIG")
if big == "rep":
    for i in range(10000):
        w(b"R" + str(i).encode() + b" " + S[:5] + SEPS["osc-bel"] + S[5:] + b" ok\n")
elif big == "rep2":
    vals = list(SEPS.values())
    w(b"".join(b"R%d " % i + S[:i % 13 + 2] + vals[i % len(vals)] + S[i % 13 + 2:] + b"\n" for i in range(10000)))
elif big == "20mb":
    line = b"ordinary line of output with no secret in it at all, just filler text\n"
    w(line * (20_000_000 // len(line)))
elif big == "20mbsec":
    line = b"ordinary line " + S[:5] + b"\x1b[31m" + S[5:] + b" filler text for volume\n"
    w(line * (20_000_000 // len(line)))
w(b"DONE-MARKER\n")
