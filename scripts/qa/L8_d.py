"""Fake-ffuf job whose argv carries secrets (QA-351), then DB/blob grep."""
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L8_lib.py")).read())
rows = int(os.environ.get("ROWS", "40")); cols = int(os.environ.get("COLS", "120"))
PORT = freeport()
ACT = '''
[[actions]]
id = "web.ffuf-hdr"
label = "ffuf: with header"
tool = "ffuf"
class = "active"
match = { service = ["http*"] }
args = ["-u", "{origin}/FUZZ", "-w", "{wordlist}", "-o", "{output_file}", "-of", "json", "-H", "X-Session-Token: CANARY_XSESS_cc33", "-H", "Private-Token: CANARY_PRIVTOK_dd44", "-H=Proxy-Authorization: Basic CANARY_PROXYAUTH_bb22", "-b", "sid=CANARY_COOKIE_ff66", "-d", "user=a&pass=CANARY_PASS_gg77", "-H", "X-Api-Key: CANARY_XAPI_jj00"]
output = "ffuf-json"
wordlist = "common"
'''
h = l8boot(rows, cols, cfg_extra=ACT)
fake_ffuf_json('{"commandline":"x","results":[{"url":"@BASE@admin","status":301,"length":169,"words":5,"lines":8}]}')
nmap_xml(J + "/scan.xml", [(PORT, "http", False)])
to_services(h); import_file(h, J + "/scan.xml")
sel(h, PORT)
h.send(b"\x1bm", .8)
h.send(ENTER, .8); show(h, 1, 25, "submenu")
for i in range(12):
    t = h.text()
    if re.search(r"▸ *ffuf: with header", t): break
    h.send(DOWN, .2)
show(h, 1, 25, "sub2")
h.send(ENTER, 1.0); show(h, 1, rows, "confirm")
h.send(b"\t", .5); h.send(ENTER, 4.0); show(h, 1, 12, "after run")
h.goto("Tools"); show(h, 1, rows, "tools")
h.send(ENTER, 1.0); show(h, 1, rows, "tools enter")
scr = h.text()
for c in CANARIES:
    if c in scr: print("SCREEN LEAK", c)
h.send(b"\x11", .5); h.send(b"\r", 1.5)
blob = scan_db_bytes()
for c in CANARIES:
    print(c, c.encode() in blob)
