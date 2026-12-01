exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L9_lib.py")).read())
rows = int(os.environ.get("ROWS", "24")); cols = int(os.environ.get("COLS", "80"))
h = l9boot(rows, cols, scope='[[include]]\nhost = "127.0.0.1"\n\n[[include]]\nhost = "2001:db8::5"\n')
X6 = ('<host><status state="up" reason="user-set"/><address addr="2001:db8::5" addrtype="ipv6"/><hostnames/><ports>'
      '<port protocol="tcp" portid="443"><state state="open" reason="syn-ack"/><service name="https" tunnel="ssl" method="probed" conf="10"/></port></ports></host>\n'
      '<host><status state="up" reason="user-set"/><hostnames><hostname name="named.test" type="user"/></hostnames><ports>'
      '<port protocol="tcp" portid="25"><state state="open" reason="syn-ack"/><service name="smtp" method="probed" conf="10"/></port></ports></host>\n')
nmap_xml(J + "/scan.xml", [(22, "ssh", False)], X6)
to_services(h)
import_file(h, J + "/scan.xml")
show(h, 1, rows, "imported")
ls = h.lines()
for name in ("127.0.0.1", "2001:db8::5", "named.test"):
    pos = [(x, y) for x, y in h.find(re.escape(name)) if y > 3]
    print("== host", name, pos)
    if not pos:
        continue
    x, y = pos[0]
    h.click(x + 1, y, t=.4)
    h.click(x + 1, y, b=2, t=.8)
    show(h, 1, rows, "menu " + name)
    for xx, yy in h.find(r"Rescan host"):
        h.click(xx + 2, yy, t=.8)
        show(h, 1, rows, "submenu " + name)
        break
    h.send(DOWN * int(os.environ.get("PICK", "0")), .2)
    h.send(ENTER, 1.0)
    show(h, 1, rows, "confirm " + name)
    h.send(b"\x1b", .4)
    h.send(b"\x1b", .4)
    h.send(b"\x1b", .4)
print("argv.log:", argv())
print("alive", h.alive())
h.quit()
