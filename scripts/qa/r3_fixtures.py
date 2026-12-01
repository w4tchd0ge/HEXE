#!/usr/bin/env python3
"""R3 QA: generate picture fixtures (benign + hostile) into argv[1]."""
import sys, os, zlib, struct, io
from PIL import Image, ImageDraw
out = sys.argv[1]; os.makedirs(out, exist_ok=True)
def w(n, d): open(os.path.join(out, n), "wb").write(d)

def grad(wd, ht):
    im = Image.new("RGB", (wd, ht))
    d = ImageDraw.Draw(im)
    for x in range(wd): d.line([(x, 0), (x, ht)], fill=(x * 255 // wd, 80, 255 - x * 255 // wd))
    d.rectangle([2, 2, wd // 2, ht // 2], outline=(255, 255, 0), width=1)
    d.ellipse([wd // 2, ht // 2, wd - 2, ht - 2], fill=(0, 255, 0))
    return im
im = grad(640, 480)
for fmt, n in (("PNG", "ok.png"), ("JPEG", "ok.jpg"), ("BMP", "ok.bmp"), ("WEBP", "ok.webp")):
    b = io.BytesIO(); im.save(b, fmt); w(n, b.getvalue())
b = io.BytesIO(); grad(16, 16).save(b, "ICO", sizes=[(16, 16)]); w("ok.ico", b.getvalue())
b = io.BytesIO(); grad(16, 16).save(b, "PNG"); w("fav16.png", b.getvalue())
fr = [grad(120, 90).rotate(a) for a in (0, 90, 180, 270)]
b = io.BytesIO(); fr[0].save(b, "GIF", save_all=True, append_images=fr[1:], duration=100, loop=0); w("anim.gif", b.getvalue())
a = Image.new("RGBA", (200, 100), (0, 0, 0, 0)); ImageDraw.Draw(a).ellipse([20, 10, 180, 90], fill=(255, 0, 0, 128))
b = io.BytesIO(); a.save(b, "PNG"); w("alpha.png", b.getvalue())
b = io.BytesIO(); grad(3000, 2000).save(b, "PNG"); w("big3000.png", b.getvalue())

def chunk(t, d): return struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d))
def png(wd, ht, idat, ct=2):
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", wd, ht, 8, ct, 0, 0, 0)) + chunk(b"IDAT", idat) + chunk(b"IEND", b"")
def zeros(n):
    c = zlib.compressobj(9); o = []; blk = b"\0" * (1 << 20)
    for _ in range(n >> 20): o.append(c.compress(blk))
    o.append(c.compress(b"\0" * (n & ((1 << 20) - 1)))); o.append(c.flush()); return b"".join(o)
w("bomb_png_65535.png", png(65535, 65535, zeros(1 << 20)))
w("bomb_png_20000.png", png(20000, 20000, zeros(20000 * (20000 * 3 + 1))))
w("bomb_png_zlib.png", png(8, 8, zeros(1 << 30)))
w("bomb_png_1x1_zlib.png", png(1, 1, zeros(300 << 20)))
w("bomb_png_trunc.png", png(640, 480, zeros(640 * 480 * 3 + 480))[:200])
g = b"GIF89a" + struct.pack("<HHBBB", 65535, 65535, 0x80, 0, 0) + b"\0\0\0\xff\xff\xff" \
    + b"\x2c" + struct.pack("<HHHHB", 0, 0, 1, 1, 0) + b"\x02\x02\x44\x01\x00" + b"\x3b"
w("bomb_gif_65535.gif", g)
fr = [Image.new("P", (64, 64), i % 200) for i in range(400)]
b = io.BytesIO(); fr[0].save(b, "GIF", save_all=True, append_images=fr[1:], duration=10, loop=0); w("manyframes.gif", b.getvalue())
b = io.BytesIO(); Image.new("RGB", (8, 8), (9, 9, 9)).save(b, "JPEG"); j = bytearray(b.getvalue())
i = j.find(b"\xff\xc0"); struct.pack_into(">HH", j, i + 5, 65500, 65500); w("bomb_jpg_65500.jpg", bytes(j))
bm = b"BM" + struct.pack("<IHHI", 54, 0, 0, 54) + struct.pack("<IiiHHIIiiII", 40, 60000, 60000, 1, 24, 0, 0, 0, 0, 0, 0)
w("bomb_bmp.bmp", bm + b"\0" * 100)
b = io.BytesIO(); Image.new("RGB", (8, 8), (9, 9, 9)).save(b, "WEBP", lossless=True); wp = bytearray(b.getvalue())
k = wp.find(b"VP8L")
if k > 0:
    bits = struct.unpack_from("<I", wp, k + 9)[0]; bits = (bits & ~((1 << 28) - 1)) | (16000 - 1) | ((16000 - 1) << 14)
    struct.pack_into("<I", wp, k + 9, bits)
w("bomb_webp.webp", bytes(wp))
w("garbage.png", b"\x89PNG\r\n\x1a\n" + os.urandom(300))
w("lie.png", b"<html>not a png</html>")

S = '<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="%s" height="%s" viewBox="0 0 200 100">%s</svg>'
shapes = '<rect width="200" height="100" fill="#246"/><circle cx="100" cy="50" r="40" fill="orange" stroke="white" stroke-width="4"/>'
w("shapes.svg", (S % (200, 100, shapes)).encode())
w("text.svg", (S % (200, 100, shapes + '<text x="20" y="60" fill="white">Hello SVG</text>')).encode())
w("ext_href.svg", (S % (200, 100, shapes + '<image href="http://127.0.0.1:1/EXTHREF.png" width="50" height="50"/><image xlink:href="file:///etc/passwd" width="10" height="10"/>'
   '<rect width="50" height="50" fill="url(http://127.0.0.1:1/EXTURL#x)"/><style>@import url(http://127.0.0.1:1/EXTIMPORT.css);</style>')).encode())
ent = '<?xml version="1.0"?><!DOCTYPE svg [<!ENTITY a "aaaaaaaaaa"><!ENTITY b "&a;&a;&a;&a;&a;&a;&a;&a;&a;&a;"><!ENTITY c "&b;&b;&b;&b;&b;&b;&b;&b;&b;&b;"><!ENTITY d "&c;&c;&c;&c;&c;&c;&c;&c;&c;&c;"><!ENTITY e "&d;&d;&d;&d;&d;&d;&d;&d;&d;&d;"><!ENTITY f "&e;&e;&e;&e;&e;&e;&e;&e;&e;&e;"><!ENTITY g "&f;&f;&f;&f;&f;&f;&f;&f;&f;&f;"><!ENTITY h "&g;&g;&g;&g;&g;&g;&g;&g;&g;&g;">]>'
w("entity_bomb.svg", (ent + S % (200, 100, '<text>&h;&h;&h;&h;</text><rect width="5" height="5"/>')).encode())
w("xxe.svg", ('<?xml version="1.0"?><!DOCTYPE svg [<!ENTITY x SYSTEM "file:///etc/passwd">]>' + S % (200, 100, '<text>&x;</text>' + shapes)).encode())
w("stroke1e30.svg", (S % (200, 100, '<line x1="0" y1="0" x2="200" y2="100" stroke="red" stroke-width="1e30"/>')).encode())
w("blur1e30.svg", (S % (200, 100, '<filter id="f"><feGaussianBlur stdDeviation="1e30"/></filter><rect width="200" height="100" fill="red" filter="url(#f)"/>')).encode())
w("morph1000.svg", (S % (200, 100, '<filter id="f"><feMorphology operator="dilate" radius="1000"/></filter><rect width="200" height="100" fill="red" filter="url(#f)"/>')).encode())
w("morph1e9.svg", (S % (200, 100, '<filter id="f" x="-1000%" y="-1000%" width="3000%" height="3000%"><feMorphology operator="erode" radius="1e9"/></filter><rect width="200" height="100" fill="red" filter="url(#f)"/>')).encode())
w("hugesize.svg", (S % ("1e9", "1e9", shapes)).encode())
w("hugesize2.svg", (S % ("100000", "100000", shapes)).encode())
w("pattern_huge.svg", (S % (200, 100, '<pattern id="p" width="1e9" height="1e9" patternUnits="userSpaceOnUse"><rect width="10" height="10" fill="red"/></pattern><rect width="200" height="100" fill="url(#p)"/>')).encode())
w("pattern_tiny.svg", (S % (200, 100, '<pattern id="p" width="0.0001" height="0.0001" patternUnits="userSpaceOnUse"><rect width="1" height="1" fill="red"/></pattern><rect width="200" height="100" fill="url(#p)"/>')).encode())
pc = '<pattern id="p0" width="10" height="10" patternUnits="userSpaceOnUse"><rect width="5" height="5" fill="red"/></pattern>'
for i in range(1, 40):
    pc += '<pattern id="p%d" width="%d" height="%d" patternUnits="userSpaceOnUse"><rect width="1000" height="1000" fill="url(#p%d)"/><rect width="1000" height="1000" fill="url(#p%d)"/></pattern>' % (i, 50 + i, 50 + i, i - 1, i - 1)
w("pattern_chain.svg", (S % (200, 100, pc + '<rect width="200" height="100" fill="url(#p39)"/>')).encode())
w("pattern_self.svg", (S % (200, 100, '<pattern id="p" width="10" height="10" patternUnits="userSpaceOnUse"><rect width="10" height="10" fill="url(#p)"/></pattern><rect width="200" height="100" fill="url(#p)"/>')).encode())
us = '<g id="g0"><rect width="1" height="1"/></g>' + "".join('<g id="g%d">%s</g>' % (i, '<use href="#g%d"/>' % (i - 1) * 10) for i in range(1, 12))
w("use_bomb.svg", (S % (200, 100, us + '<use href="#g11"/>')).encode())
w("deep.svg", (S % (200, 100, "<g>" * 5000 + "<rect width='5' height='5'/>" + "</g>" * 5000)).encode())
w("svg_in_svg.svg", (S % (200, 100, '<image href="data:image/svg+xml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHdpZHRoPSIxMCIgaGVpZ2h0PSIxMCI+PHJlY3Qgd2lkdGg9IjEwIiBoZWlnaHQ9IjEwIi8+PC9zdmc+" width="50" height="50"/>' + shapes)).encode())
w("broken.svg", b"<svg xmlns='http://www.w3.org/2000/svg'><rect")
print("ok", len(os.listdir(out)))
b = io.BytesIO(); grad(32, 32).convert("RGBA").save(b, "ICO", sizes=[(32, 32), (16, 16)]); w("rgba.ico", b.getvalue())
