#!/usr/bin/env python3
"""Egress canary: accepts TCP on 127.0.0.1:port and logs every connection to logfile. argv: port logfile."""
import sys, socket
s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
s.bind(("127.0.0.1", int(sys.argv[1]))); s.listen(50)
while True:
    c, a = s.accept()
    open(sys.argv[2], "a").write("CONN %s\n" % (a,)); c.close()
