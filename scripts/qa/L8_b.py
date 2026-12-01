exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L8_lib.py")).read())
rows = int(os.environ.get("ROWS", "24")); cols = int(os.environ.get("COLS", "80"))
PORT = freeport()
h = l8boot(rows, cols)
nmap_xml(J + "/scan.xml", [(PORT, "http", False), (PORT+1, "ssh", False)])
to_services(h); import_file(h, J + "/scan.xml")
B = "http://127.0.0.1:%d" % PORT
cmd = ('ffuf -u {B}/FUZZ?key=CANARY_QKEY_hh88 -w /x -H "Authorization: Bearer CANARY_BEARER_aa11" '
       '-H=Proxy-Authorization:Basic_CANARY_PROXYAUTH_bb22 -H "X-Session-Token: CANARY_XSESS_cc33" '
       '-H "Private-Token: CANARY_PRIVTOK_dd44" -H "\\"X-Auth-Token\\": CANARY_QUOTEDHDR_ee55" '
       '-b sid=CANARY_COOKIE_ff66 -d "user=a&pass=CANARY_PASS_gg77" -H \'X-Api-Key: CANARY_XAPI_jj00\' '
       '--H "X-Secret: CANARY_LONGH_kk11" -x https://user:CANARY_URLPW_ii99@proxy.test:8080 '
       '-u https://bob:CANARY_URLPW_ii99@127.0.0.1:{P}/FUZZ').format(B=B, P=PORT)
ffuf_json(J + "/sec.json", cmd, [B + "/admin", B + "/x?a=1"])
prompt_import(h, J + "/sec.json", 2.0); show(h, 1, rows, "after import")
scr = h.text()
for c in CANARIES + ["CANARY_CONFIG_zz"]:
    if c in scr: print("SCREEN LEAK", c)
# open Imports list rows: select host and look at details
h.send(b"\x1b", .3)
for x, y in h.find(r"sec\.json"):
    h.click(x + 1, y, t=.6); break
show(h, 1, rows, "details")
scr = h.text()
for c in CANARIES + ["CANARY_CONFIG_zz"]:
    if c in scr: print("SCREEN LEAK2", c)
h.send(b"\x11", .5); h.send(b"\r", 1.5)
blob = scan_db_bytes()
print("db bytes", len(blob))
for c in CANARIES + ["CANARY_CONFIG_zz"]:
    print(c, c.encode() in blob)
# decompress any zstd frames in data files and in sqlite blobs
try:
    import zstandard
    HAVE = True
except Exception:
    HAVE = False
print("zstandard module", HAVE)
print("alive", h.alive())
