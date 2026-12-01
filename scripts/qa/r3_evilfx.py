import struct, zlib, sys, os
out = sys.argv[1]
def chunk(t, d): return struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d))
sig = b"\x89PNG\r\n\x1a\n"
open(out + "/evil_chunk.png", "wb").write(sig + chunk(b"\x1b[2J", b"") + chunk(b"IEND", b""))
open(out + "/evil_chunk2.png", "wb").write(sig + chunk(b"\x1b]0;", b"x") + chunk(b"\x07\x07\x07\x07", b""))
open(out + "/evil_chunk3.png", "wb").write(sig + chunk(b"\x1b[31", b"x") + chunk(b"\x1bP1$", b""))
# bad svg with control chars in error
open(out + "/evil.svg", "wb").write(b"<svg xmlns='http://www.w3.org/2000/svg'><\x1b[2J\x1b]0;PWN\x07 /></svg>")
open(out + "/evil2.svg", "wb").write(b"<svg xmlns='http://www.w3.org/2000/svg'><rect fill='\x1b[2J\x1b]52;c;QUJD\x07'/><\x1b]0;PWN\x07></svg>")
open(out + "/evil3.svg", "wb").write(b"\x1b]52;c;QUJD\x07<svg xmlns='http://www.w3.org/2000/svg'><rect width='\x1b[2J'/></svg>")
open(out + "/evil_gif.gif", "wb").write(b"GIF89a\x1b[2J\x1b]52;c;QUJD\x07" + os.urandom(20))
open(out + "/evil_jpg.jpg", "wb").write(b"\xff\xd8\xff\xe0\x1b[2J\x1b]52;c;QUJD\x07" + os.urandom(20))
open(out + "/evil_webp.webp", "wb").write(b"RIFF\x20\x00\x00\x00WEBP\x1b[2J\x1b]52;c;QUJD\x07" + os.urandom(20))
