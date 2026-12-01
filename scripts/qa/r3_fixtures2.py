#!/usr/bin/env python3
"""R3 QA: odd-but-legal picture variants into argv[1]."""
import sys, os, io
from PIL import Image, ImageDraw
out = sys.argv[1]
def w(n, d): open(os.path.join(out, n), "wb").write(d)
def save(n, im, fmt, **k):
    b = io.BytesIO(); im.save(b, fmt, **k); w(n, b.getvalue())
base = Image.new("RGB", (200, 120)); d = ImageDraw.Draw(base)
for x in range(200): d.line([(x, 0), (x, 120)], fill=(x, 255 - x, 128))
d.ellipse([40, 20, 160, 100], outline=(255, 255, 255), width=3)
save("odd_interlaced.png", base, "PNG", interlace=1) if False else None
try: save("odd_gray16.png", base.convert("L").convert("I;16"), "PNG")
except Exception as e: print("gray16", e)
save("odd_gray.png", base.convert("L"), "PNG")
save("odd_palette_trans.png", base.convert("P"), "PNG", transparency=0)
save("odd_la.png", base.convert("LA"), "PNG")
save("odd_cmyk.jpg", base.convert("CMYK"), "JPEG")
save("odd_progressive.jpg", base, "JPEG", progressive=True)
save("odd_gray.jpg", base.convert("L"), "JPEG")
save("odd_lossy.webp", base, "WEBP", quality=30)
fr = [base.rotate(a) for a in (0, 90, 180)]
save("odd_anim.webp", fr[0], "WEBP", save_all=True, append_images=fr[1:], duration=100, loop=0)
save("odd_tiff.tiff", base, "TIFF")
save("odd_1x1.png", Image.new("RGB", (1, 1), (255, 0, 0)), "PNG")
save("odd_1x1000.png", Image.new("RGB", (1, 1000), (0, 255, 0)), "PNG")
save("odd_1000x1.png", Image.new("RGB", (1000, 1), (0, 0, 255)), "PNG")
save("odd_16384x1.png", Image.new("RGB", (16384, 1), (0, 0, 255)), "PNG")
save("odd_4000x4000.png", Image.new("RGB", (4000, 4000), (10, 200, 10)), "PNG")
save("odd_bmp_rgba.bmp", base.convert("RGBA"), "BMP")
save("odd_ico_multi.ico", base.convert("RGBA"), "ICO", sizes=[(16, 16), (32, 32), (48, 48), (256, 256)])
save("odd_exif.jpg", base, "JPEG", exif=Image.Exif())
# SVG variants
S = '<svg xmlns="http://www.w3.org/2000/svg" %s>%s</svg>'
w("odd_nosize.svg", (S % ("", '<rect width="50" height="30" fill="red"/>')).encode())
w("odd_viewbox_only.svg", (S % ('viewBox="0 0 50 30"', '<rect width="50" height="30" fill="red"/>')).encode())
w("odd_percent.svg", (S % ('width="100%" height="100%"', '<rect width="50" height="30" fill="red"/>')).encode())
w("odd_empty.svg", (S % ("", "")).encode())
w("odd_zero.svg", (S % ('width="0" height="0"', '<rect width="5" height="5"/>')).encode())
w("odd_neg.svg", (S % ('width="-5" height="10"', '<rect width="5" height="5"/>')).encode())
w("odd_gradient.svg", (S % ('width="200" height="100"', '<defs><linearGradient id="g"><stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue"/></linearGradient></defs><rect width="200" height="100" fill="url(#g)"/>')).encode())
w("odd_utf16.svg", (S % ('width="20" height="20"', '<rect width="20" height="20"/>')).encode("utf-16"))
w("odd_bom.svg", b"\xef\xbb\xbf" + (S % ('width="20" height="20"', '<rect width="20" height="20" fill="green"/>')).encode())
print("ok")
