"""Loopback logging server: tv4_server.py PORT LOGFILE"""
import http.server, sys


class H(http.server.BaseHTTPRequestHandler):
    def do_GET(s):
        open(sys.argv[2], "a").write("%s %s %s\n" % (s.command, s.path, s.headers.get("Host")))
        s.send_response(200)
        s.send_header("Content-Length", "2")
        s.end_headers()
        s.wfile.write(b"ok")

    do_POST = do_GET

    def log_message(*a):
        pass


http.server.ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), H).serve_forever()
