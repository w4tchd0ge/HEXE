exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s6lib.py")).read())
cols = int(os.environ.get("COLS", "80")); rows = int(os.environ.get("ROWS", "24"))
SEEN = []
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "L7_lib.py")).read().split("def curl")[0].split("SEEN = []")[1])
PORT = freeport(); app(PORT)
ACT = '''
[[actions]]
id = "t.ffuf.lit"
label = "ffuf: literal hdrs"
tool = "ffuf"
class = "active"
match = { port = [%d] }
args = ["-u", "{origin}/FUZZ", "-w", "{wordlist}", "-H", "Authorization: Bearer LITSECRET", "-H", "X-Token: tok123", "-H", "X-Api-Key: LITKEY", "-b", "sid=ffufcookie", "-of", "json", "-o", "{output_file}", "-noninteractive"]
output = "ffuf-json"
wordlist = "common"
''' % PORT
h = s6boot(rows, cols, cfg_extra=ACT)
A = "http://127.0.0.1:%d" % PORT
fake_ffuf_json('{"commandline":"x","results":[{"url":"@BASE@admin","status":301,"length":169}]}', base=A + "/")
nmap_xml(J + "/scan.xml", [(PORT, "http", False)])
to_services(h); import_file(h, J + "/scan.xml"); sel(h, PORT)
h.send(b"\x1bm", .8); h.send(ENTER, .6); scr = lambda l: show(h, 1, rows, l); scr("run menu")
h.send(DOWN, .2); h.send(DOWN, .2)
scr("on literal")
h.send(ENTER, 1.0); scr("confirm")
h.send(ENTER, 3.0); scr("after run")
sel(h, PORT); h.send(b"\x1b[C", .5)
for x, y in h.find(r"URLs · \d"):
    if y > 3: h.click(x + 2, y, t=.4); break
h.send(ENTER, 1.0); h.send(b"\x12", 1.2); h.goto("Recast"); scr("recast")
t = h.text()
print("LITSECRET" in t, "redacted" in t, "tok123" in t, "ffufcookie" in t, "LITKEY" in t)
h.send(b"\x1bt", 1.0); scr("picker")
print("SEEN:", len(SEEN))
h.quit()
