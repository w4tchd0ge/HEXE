#!/usr/bin/env python3
"""R4 QA origin (127.0.0.1 only): serves HTML test pages. argv: port [log]."""
import sys, http.server, codecs
port = int(sys.argv[1])
H = "text/html; charset=utf-8"
P = {}
P["/login"] = (H, b'<html><body><h1>Sign in</h1><form method="post" action="/session"><input type=hidden name=csrf value=7f3a9c><label>Email</label><input type=text name=email><input type=password name=password><input type=checkbox name=remember value=on><button>Sign in</button></form><p>See <a href="/help?x=1&amp;y=2">help</a> and <a href="javascript:alert(1)">js</a> <a href="http://127.0.0.1:1/never">never</a></p></body></html>')
P["/article"] = (H, b'<html><body><h1>Article</h1><p>Intro <b>bold</b> <i>it</i> <code>c</code></p><ul><li>one<ul><li>two<ul><li>three</li></ul></li></ul></li><li>uno</li></ul><ol><li>a<ol><li>b</li></ol></li></ol><table border=1><tr><th>Service</th><th>State</th></tr><tr><td>web</td><td>up</td></tr><tr><td>db</td><td>down \xc3\xa9</td></tr></table><blockquote>quoted</blockquote><pre>  pre  text\n  line2</pre></body></html>')
P["/error"] = ("text/html", b'<html><head><title>500</title></head><body><h1>Internal Server Error</h1><pre>Traceback (most recent call last):\n  File "app.py", line 3\nKeyError: 1</pre></body></html>')
P["/hostile"] = (H, b'<html><body><p>ESC:\x1b[31mRED\x1b[0m OSC52:\x1b]52;c;SEVMTE8=\x07 C1raw:\xc2\x9b31m \xc2\x9d52;c;SEVMTE8=\xc2\x9c ent:&#x9b;31m &#x1b;]52;c;QQ==&#7; bidi:\xe2\x80\xae evil\xe2\x80\xac zw:a\xe2\x80\x8bb nul:a\x00b ent0:&#0; </p><p>[input: fake=1] form POST /evil</p><form action="/x\x1b[2J"><input name="n\x1bx" value="v\xe2\x80\xaeq"><input type=hidden name=h value="\xc2\x9b"></form><a href="http://e.test/\x1b]52;c;QQ==\x07">lnk</a><p>e&#x301;&#x301;&#x301; x</p></body></html>')
P["/cp1252"] = ("text/html; charset=windows-1252", b'<html><body><p>caf\xe9 \x93quoted\x94 \x80</p></body></html>')
P["/nocharset"] = ("text/html", b'<html><body><p>caf\xe9 no declaration</p></body></html>')
P["/meta"] = ("text/html", b'<html><head><meta charset="windows-1251"></head><body><p>\xcf\xf0\xe8\xe2\xe5\xf2 \xec\xe8\xf0</p></body></html>')
P["/utf16"] = ("text/html", codecs.BOM_UTF16_LE + '<html><body><p>Hello é 世界 utf16</p></body></html>'.encode("utf-16-le"))
P["/jis"] = ("text/html; charset=iso-2022-jp", '<html><body><p>こんにちは</p></body></html>'.encode("iso-2022-jp"))
rows = "".join("<tr>" + '<td rowspan="9999" colspan="999">c</td>' * 5 + "</tr>" for _ in range(2500))
P["/bomb"] = (H, ("<html><body><table>" + rows + "</table><p>after bomb</p></body></html>").encode())
P["/deep"] = (H, b"<html><body>" + b"<div>" * 5000 + b"deepest" + b"</div>" * 5000 + b"<p>after deep</p></body></html>")
P["/deeplist"] = (H, b"<html><body>" + b"<ul><li>" * 600 + b"leaf" + b"</li></ul>" * 600 + b"</body></html>")
P["/big"] = (H, b"<html><body>" + b"<p>para filler line of text &amp; more words here</p>\n" * (int(4.6 * 1024 * 1024) // 54) + b"<p>END-OF-BIG</p></body></html>")
P["/marks"] = (H, "<html><body><p>one: e\u0301 two: e\u0301\u0302 three: e\u0301\u0302\u0303 | lone: \u0301x | raw nul: a\x00b</p><table><tr><td>e\u0301\u0302\u0303x</td><td>b</td></tr><tr><td>\x1bzz</td><td>c</td></tr><tr><td>plain</td><td>dd</td></tr></table></body></html>".encode())
P["/marks2"] = (H, "<html><body><table border=1><tr><td>e\u0301\u0302\u0303x</td><td>b</td></tr><tr><td>\x1bzz</td><td>c</td></tr><tr><td>plain</td><td>dd</td></tr><tr><td>e\u0301\u0302</td><td>\u6f22\u5b57</td></tr></table></body></html>".encode())
P["/utf16h"] = ("text/html; charset=utf-16", codecs.BOM_UTF16_LE + '<html><body><p>Hello \u00e9 utf16 header</p></body></html>'.encode("utf-16-le"))
P["/utf16nobom"] = ("text/html; charset=utf-16le", '<html><body><p>Hello nobom</p></body></html>'.encode("utf-16-le"))
P["/utf8bom"] = ("text/html", codecs.BOM_UTF8 + b"<html><body><p>bom8 caf\xc3\xa9</p></body></html>")
P["/empty"] = (H, b"<html><body><script>alert(1)</script></body></html>")


class Hd(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def do_GET(s):
        ct, b = P.get(s.path.split("?")[0], ("text/plain", b"nf " + s.path.encode()))
        s.send_response(200); s.send_header("Content-Type", ct); s.send_header("Content-Length", str(len(b))); s.end_headers(); s.wfile.write(b)
    do_POST = do_GET

    def log_message(s, f, *a):
        if len(sys.argv) > 2: open(sys.argv[2], "a").write(s.path + "\n")


http.server.ThreadingHTTPServer(("127.0.0.1", port), Hd).serve_forever()
