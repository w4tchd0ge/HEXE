exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s6lib.py")).read())
import base64
h = s6boot(24, 80, cfg_extra='[clipboard]\nbackend = "osc52"\n')
to_creds(h)
def leaked(): 
    r = h.raw
    return b"\x1b]52" in r, base64.b64encode(CANARY.encode())[:12] in r
h.send(b"a", .5); fill(h, label="c1", user="u", secret=CANARY, save=False)
n0 = len(h.raw)
def chk(name):
    new = h.raw[n0:]
    print(name, "osc52 emitted:", b"\x1b]52" in new, "canary b64:", base64.b64encode(CANARY.encode())[:10] in new, "| toast:", [l.strip() for l in h.lines() if "never copied" in l or "Copied" in l or "opied" in l][-1:])
h.send(b"\x01", .3); chk("ctrl+a")
h.send(b"\x03", .5); chk("ctrl+c")
h.send(b"\x18", .5); chk("ctrl+x")
print("secret still", [l for l in h.lines() if "Password" in l][:1])
h.send(b"\x1b[99;6u", .3)  # ctrl+shift+c
chk("ctrl+shift+c")
h.send(b"\x1b[45;5u", .3); chk("ctrl+insert") 
h.send(b"\x1b[2;5~", .3); chk("ctrl+insert legacy")
h.send(b"\x1b[3;2~", .3); chk("shift+del cut")
# mouse selection over secret, right click
rows = [(x,y) for x,y in h.find(r"Password")]
print(rows)
y = rows[0][1] if rows else 13
h.send("\x1b[<0;20;%dM\x1b[<32;40;%dM\x1b[<0;40;%dm" % (y, y, y), .4)
chk("mouse select")
h.send("\x1b[<2;30;%dM\x1b[<2;30;%dm" % (y, y), .5)
show(h, 3, 24, "after right click on secret")
chk("rightclick")
h.send(b"\x1b", .4)
# palette copy
h.send(b"\x10", .4); h.send(b"Copy", .5); show(h, 3, 24, "palette copy")
h.send(b"\r", .5); chk("palette copy"); show(h, 20, 24)
h.send(b"\x1b", .3); h.send(b"\x1b", .3)
print("form open", h.has("Add credential"))
# paste after: label field
h.send(b"\t", .2)
h.send(b"\x16", .4); show(h, 7, 14, "ctrl+v in label after all that")
h.quit()
