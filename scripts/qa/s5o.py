exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s5lib.py")).read())
PORT = freeport(); srv = serve(PORT)
cols = int(os.environ.get("COLS", "120")); rows = int(os.environ.get("ROWS", "40"))
h = s5boot(rows, cols)
ciphers = "".join('<cipher status="accepted" sslversion="TLSv1.0" bits="40" cipher="C%d-\\x1b[2J" strength="weak"/>' % i for i in range(3000))
xml = ('<?xml version="1.0"?><document><ssltest host="localhost" port="8443">'
       '<protocol type="ssl" version="2" enabled="1"/><protocol type="tls" version="1.0" enabled="1"/>' + ciphers +
       '<certificates><certificate type="short"><signature-algorithm>md5WithRSA\\x1b]52;c;aGk=\\x07</signature-algorithm><pk error="false" type="RSA" bits="512"/>'
       '<subject><![CDATA[www.example\\x1b]0;PWNED\\x07\\u202eevil]]></subject><issuer><![CDATA[' + 'I' * 5000 + ']]></issuer><self-signed>true</self-signed><expired>true</expired>'
       '<not-valid-after>Jan  1 00:00:00 2000 GMT</not-valid-after></certificate></certificates></ssltest></document>')
body = "#!/bin/bash\nprintf '%s\\n' '" + xml.replace("'", "'\\''") + "'\n"
open(J + "/bin/sslscan", "w").write(body); os.chmod(J + "/bin/sslscan", 0o755)
nmap_xml(J + "/scan.xml", [(PORT, "http", False), (8443, "http", True)])
to_services(h); import_file(h, J + "/scan.xml")
sel(h, 8443)
h.send(b"\x1bm", .8); h.send(ENTER, .8); h.send(DOWN, .2); h.send(DOWN, .2); h.send(ENTER, 1.0); h.send(ENTER, 4.0); print(h.sc.lines()[rows - 1])
show(h, 3, rows - 2, "TLS block (hostile)")
print("ctl", h.sc.ctl, "52 in raw:", b"\x1b]52" in h.raw, "title in raw:", b"PWNED" in h.raw and b"\x1b]0;PWNED" in h.raw)
h.send(b"\x1bf", 1.5); print("Alt+F:", h.sc.lines()[rows - 1])
h.send(b"\x1b0", 1.0)
h.send(b"\x1b[B" * 0, .1)
show(h, 1, 30, "findings")
print("alive", h.alive(), h.rss())
h.quit()
