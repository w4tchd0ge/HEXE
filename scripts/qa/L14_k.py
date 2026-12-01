exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L14_lib2.py")).read())
# scope import prompt keeps a refusal while the path is edited; resize with a refusal open; mouse on prompt buttons
h = s5boot(rows, cols, scope=SCOPE)
mkfx()
h.goto("Target")
for x, y in h.find(r"Scope"):
    if y == 2: h.click(x + 2, y, t=.6); break
h.send(b"\x10", .3); h.send(b"Import scope", .4); show(h, 1, 8, "palette"); h.send(ENTER, .6)
h.paste(b"/nonexistent/dir/scope.txt", .3); h.send(ENTER, 1.2); show(h, 1, rows, "scope import refused")
h.send(b"y", .4); show(h, 1, rows, "after typing")
for (c_, r_) in ((60, 15), (40, 10), (20, 8), (120, 40), (80, 24)):
    h.size(r_, c_); h.pump(.5); print("resized", c_, r_, h.alive())
    if (c_, r_) in ((40, 10), (60, 15)): show(h, 1, r_, "resized %dx%d" % (c_, r_))
h.send(b"\x1b", .4); show(h, 1, rows, "esc")
# services import prompt via mouse: refusal then click Cancel
to_services(h)
h.send(b"i", .5); h.paste((FX + "normal_nohost.nmap").encode(), .3)
for x, y in h.find(r"\[ Import \]"): h.click(x + 3, y, t=1.0); break
show(h, 1, rows, "refused via click Import")
for x, y in h.find(r"\[ Cancel \]"): h.click(x + 3, y, t=.6); break
show(h, 1, rows, "after click Cancel")
h.quit()
