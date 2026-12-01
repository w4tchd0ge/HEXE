exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L7_lib.py")).read())
# mouse: click the template row, pick Plain GET by click, Ctrl+Z; Settings url_template -> plain
PORT = freeport(); app(PORT)
h = s5boot(rows, cols)
A = "http://127.0.0.1:%d" % PORT
curl(h, A + "/account", "Cookie: sid=GOOD", "Authorization: Bearer GOODTOK")
fake_ffuf_json('{"commandline":"x","results":[{"url":"@BASE@admin","status":301,"length":169}]}', base=A + "/")
nmap_xml(J + "/scan.xml", [(PORT, "http", False)])
goto_urls(h, PORT)
h.send(ENTER, 1.0)
for x, y in h.find(r"\[ Send to Recast \]"):
    h.click(x + 3, y, t=1.0); break
h.goto("Recast"); scr(h, "recast")
for x, y in h.find(r"Template:"): h.click(x + 3, y, t=1.0); break
scr(h, "after click on row")
for x, y in h.find(r"Plain GET \(no"): h.click(x + 3, y, t=1.0); break
scr(h, "after click plain")
h.send(b"\x1a", .8); scr(h, "undo")
# settings
h.goto("Settings")
for x, y in h.find(r"Target"):
    if y > 3: h.click(x + 2, y, t=.6); break
scr(h, "settings target")
h.send(b"\x1b[C", .4)
for x, y in h.find(r"URL template|url_template"): h.click(x + 3, y, t=.5); break
h.send(ENTER, .6); scr(h, "editing")
h.send(DOWN, .4); scr(h, "down"); h.send(ENTER, .8); scr(h, "after enter")
print(open(cfgpath()).read())
h.goto("Target"); h.send(b"\x12", 1.2); h.goto("Recast"); scr(h, "after settings plain, Ctrl+R")
