exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s6lib.py")).read())
h = s6boot(24, 80, kc="memory")
to_creds(h)
def clk(pat, dx=1, t=.6, b=0):
    o = h.find(pat)
    if not o: print("  NOT FOUND", pat); return False
    h.click(o[0][0] + dx, o[0][1], b, t); return True
print("click + Add:", clk(r"\+ Add"), h.has("Add credential"))
# click fields
clk(r"Label  "); h.send(b"mouse1", .3)
clk(r"‹ Password"); print("kind after click:", [l.strip(" │┃") for l in h.lines() if l.strip(" │┃").startswith("Kind")])
clk(r"Kind"); clk(r"‹ "); 
print("kind:", [l.strip(" │┃") for l in h.lines() if l.strip(" │┃").startswith("Kind")])
clk(r"User   "); h.send(b"musr", .3)
clk(r"Hosts  "); h.send(b"127.0.0.1", .3)
o = h.find(r"Password|Hash|Token|Passphrase")
for x, y in h.find(r"(Password|Hash|Token|Passphrase) {3}"): h.click(x + 3, y, 0, .4); break
h.paste("mouse-secret", .4)
show(h, 7, 20, "form filled by mouse")
# resize mid-form
for (r, c) in ((16, 60), (12, 40), (8, 20), (24, 80), (60, 200), (24, 80)):
    h.size(r, c); h.pump(.6); print("--- resized", r, c); show(h, 1, r)
print("form open after resizes:", h.has("Add credential") or h.has("Add cred"))
clk(r"\[ Save"); show(h, 3, 12, "after Save click")
# row interactions
h.size(24, 80); h.pump(.5)
o = h.find(r"mouse1")
print("row", o)
if o:
    x, y = o[0]; h.click(x, y, 0, .4); print("selected", [l for l in h.lines() if "▸ mouse1" in l][:1])
    h.dbl(x, y); h.pump(.6); print("dbl-click edit:", h.has("Edit credential"))
    clk(r"\[ Cancel"); print("cancel closes:", not h.has("Edit credential"))
    h.click(x, y, 2, .6); show(h, 3, 24, "right-click menu")
    for lbl in (r"Edit…", r"Test unlock", r"Delete…", r"Add…"):
        print("menu item", lbl, bool(h.find(lbl)))
    h.send(b"\x1b", .3)
    # hover over toolbar buttons
    o2 = h.find(r"Test unlock")
    if o2:
        h.send("\x1b[<35;%d;%dM" % (o2[0][0] + 2, o2[0][1] + 1), .4)
        print("hover cell attrs:", h.sc.g[o2[0][1]][o2[0][0] + 1].at, h.sc.g[o2[0][1]][o2[0][0] + 1].bg)
    clk(r"Test unlock"); h.pump(.8); print("test via click:", h.lines()[23].strip()[-50:])
    clk(r"Delete  *$", 1) 
    clk(r"Delete"); show(h, 3, 24, "delete via toolbar"); clk(r"\[ Cancel"); 
    clk(r"\[ Delete"); 
h.quit()
