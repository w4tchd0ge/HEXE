import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r3lib.py")).read())
proto = sys.argv[1]
s = boot(paths=("/ok.png", "/shapes.svg", "/anim.gif"), rows=40, cols=120, extra_cfg='[render]\nprotocol = "%s"\n' % proto)
n0 = len(s.raw)
sel(s, 0); s.send(ALT_R, 2.0)
print(pane(s, 23, 40, 60))
seg = s.raw[n0:]
print(len(seg))
# find graphics escapes
for pat, name in ((rb"\x1b_G[^\x1b]*\x1b\\", "kitty"), (rb"\x1b\]1337;[^\x07\x1b]*(?:\x07|\x1b\\)", "iterm2"), (rb"\x1bP[0-9;]*q[^\x1b]*\x1b\\", "sixel")):
    ms = list(re.finditer(pat, seg))
    print(name, len(ms), [ (m.group(0)[:80], len(m.group(0))) for m in ms[:3]])
sel(s, 1); s.pump(1.5); 
seg2 = s.raw[n0 + len(seg):]
print("after switch row: kitty-delete", seg2.count(b"a=d"), [m.group(0)[:60] for m in re.finditer(rb"\x1b_Ga=d[^\x1b]*\x1b\\", seg2)][:3])
print(pane(s, 23, 40, 60))
s.send(b"\x11", 1.0)  # ctrl+q?
print("alive", s.alive())
