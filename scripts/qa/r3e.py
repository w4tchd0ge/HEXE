import os, base64, zlib
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r3lib.py")).read())
CPAL = b"\x1b[112;6u"
s = boot(paths=["/ok.png", "/shapes.svg", "/text.svg"], rows=40, cols=120, extra_cfg='[render]\nprotocol = "kitty"\n')
sel(s, 0); s.send(ALT_R, 1.5)
n1 = len(s.raw)
s.send(CPAL, .8); s.send("image", .8)
print(pane(s, 1, 40))
seg = s.raw[n1:]
print("palette opened: deletes", re.findall(rb"\x1b_Ga=d[^\x1b]*\x1b\\", seg)[:3], "retransmit", seg.count(b"\x1b_Ga=T"))
n2 = len(s.raw); s.send(b"\x1b", 1.2)
seg = s.raw[n2:]
print("palette closed: retransmit", seg.count(b"\x1b_Ga=T"), seg.count(b"a=p"))
# run protocol cycle via palette
s.send(CPAL, .6); s.send("image protocol", .6); print(pane(s, 1, 40))
s.send(b"\r", .8)
print([l for l in s.sc.lines() if "rotocol" in l or "Image" in l][:4])
s.kill()
