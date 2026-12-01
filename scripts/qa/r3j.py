"""R3: SVG with external references pointing at the live origin; any hit besides the svg itself is a leak."""
import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r3lib.py")).read())
fresh()
op = rorigin()
SV = '<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="200" height="100" viewBox="0 0 200 100">%s</svg>'
u = "http://127.0.0.1:%d" % op
body = ('<rect width="200" height="100" fill="#246"/><image href="%s/EXTHREF.png" width="50" height="50"/><image xlink:href="%s/EXTXLINK.png" width="10" height="10"/>'
        '<rect width="50" height="50" fill="url(%s/EXTURL.svg#x)"/><style>@import url(%s/EXTIMPORT.css); rect{fill:url(%s/EXTCSS.svg#a)}</style>'
        '<use href="%s/EXTUSE.svg#a"/><image href="file:///etc/passwd" width="5" height="5"/><image href="../ok.png" width="5" height="5"/>'
        '<filter id="f"><feImage href="%s/EXTFEIMG.png"/></filter><rect width="9" height="9" filter="url(#f)"/>') % ((u,) * 7)
open(FX + "/ext_live.svg", "w").write(SV % body)
s = mk(40, 120, extra_cfg=""); s.op = op
curl(s, u + "/ext_live.svg"); s.send(b"\x1bp", .5)
sel(s, 0); s.send(ALT_R, 2.5); print(pane(s, 23, 39, 60))
s.send(b"\x1bn", 1.0); print(pane(s, 23, 26, 60))
log = open(EXTLOG).read(); print("origin log:", log.split())
print("LEAK" if any("EXT" in l for l in log.split()) else "no external fetches")
s.kill()
