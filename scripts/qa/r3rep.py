import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r3lib.py")).read())
s = boot(paths=["/ok.png", "/text.svg"], rows=40, cols=120, extra_cfg='[render]\nprotocol = "kitty"\n')
sel(s, 0); s.send(b"\x12", .8)
s.click(s.sc.lines()[0].index("Recast") + 2, 1, t=.8)
n = len(s.raw)
s.send(b"\x1b[32;5u", 2.0)
s.send(ALT_R, 2.0)
seg = s.raw[n:]
print(pane(s, 1, 40, 60)[:2400])
print("kitty transmits", seg.count(b"\x1b_Ga=T"), "deletes", len(re.findall(rb"\x1b_Ga=d,d=I", seg)))
n = len(s.raw)
s.send(b"\x1bn", 1.2); print("alt+n:", [l for l in s.sc.lines() if "▸" in l][:2])
seg = s.raw[n:]; print("  deletes", len(re.findall(rb"\x1b_Ga=d,d=I", seg)), "transmits", seg.count(b"\x1b_Ga=T"))
# open a new recast tab, picture must go
n = len(s.raw); s.send(b"\x0e", 1.0); seg = s.raw[n:]
print("new tab: deletes", len(re.findall(rb"\x1b_Ga=d,d=I", seg)))
s.kill()
