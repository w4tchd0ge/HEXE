exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L9_lib.py")).read())
rows = int(os.environ.get("ROWS", "24")); cols = int(os.environ.get("COLS", "80"))
h = l9boot(rows, cols, scope='[[include]]\nhost = "*"\n')
to_services(h)
BAD = ["127.0.0.1/33", "::1/129", "10.0.0.0/-1", "10.0.0.0/", "-oX", "-iL /etc/passwd", "127.0.0.1 -iL /etc/passwd",
       "10.0.0.1-5", "10.0.0.*", "10.0.0.1,-sU", "127.0.0.1;id", "$(id)", "127.1", "0x7f.1", "127.0.0.1 ::1",
       "a b/../c", "10.0.0.0/8/8", "--script=x", "127.0.0.1\t-p-", "[::1]", "::1%eth0", "10.0.0.1-10.0.0.5", "😀.test",
       "10.0.0.0/32", "::/128", "127.0.0.1/0", "localhost,127.0.0.1"]
for t in BAD:
    h.send(b"n", .5)
    h.send(b"\x7f" * 80, .1)
    h.send(t.encode(), .2)
    h.send(ENTER, .8)
    ls = [l.strip(" │┃") for l in h.lines() if l.strip()]
    res = [l for l in ls if any(k in l for k in ("Run nmap", "refus", "not ", "Not ", "invalid", "Invalid", "range", "prefix", "Checking", "Type a"))]
    dlg = any("Run nmap" in l for l in ls)
    print("%-32r dialog=%s | %s" % (t, dlg, " / ".join(res)[:150]))
    h.send(b"\x1b", .3)
    h.send(b"\x1b", .3)
print("argv.log:", argv())
print("alive", h.alive())
h.quit()
