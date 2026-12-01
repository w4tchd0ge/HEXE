exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L10_lib.py")).read())
P = 41000
EXTRA = '''
[[actions]]
id = "web.brute"
label = "brute: intrusive thing with a very long label indeed"
tool = "ffuf"
class = "intrusive"
match = { service = ["http*"] }
args = ["-u", "{origin}/FUZZ", "-w", "{wordlist}", "-of", "json", "-o", "{output_file}"]
wordlist = "common"
output = "ffuf-json"
[[actions]]
id = "web.tok"
label = "tok: needs secret"
tool = "ffuf"
class = "active"
match = { service = ["http*"] }
args = ["-u", "{origin}/FUZZ", "-w", "{wordlist}", "-of", "json", "-o", "{output_file}"]
wordlist = "common"
secret_env = "MY_TOKEN"
output = "ffuf-json"
[[actions]]
id = "web.argv"
label = "argv: secret in argv"
tool = "ffuf"
class = "active"
match = { service = ["http*"] }
args = ["-u", "{origin}/FUZZ", "-H", "X: {creds.password}", "-of", "json", "-o", "{output_file}"]
secret_in_argv = true
output = "ffuf-json"
'''
h = boot([P, P+1, P+2], oos_ports=[P+5], cfg_extra=EXTRA)
palette(h, "Run action on matching"); h.send(ENTER, 1.0); show(h, 1, rows, "pick")
for i in range(3): h.send(DOWN, .2)
show(h, 1, rows, "cursor on 4th")
h.send(ENTER, .8); show(h, 20, rows, "after enter on disabled")
h.send(b"\x1b", .5)
# filter
h.send(b"/", .3); h.send(b"41001", .3); h.send(ENTER, .5); show(h, 1, 6, "filtered")
palette(h, "Run action on matching"); h.send(ENTER, 1.0); show(h, 1, rows, "pick filtered")
h.send(b"\x1b", .5)
h.quit()
