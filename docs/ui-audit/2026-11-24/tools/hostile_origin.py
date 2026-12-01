#!/usr/bin/env python3
"""Loopback-only origin that answers with awkward or hostile content.

Usage: hostile_origin.py PORT        (binds 127.0.0.1 only)

Send requests to it THROUGH your own hexe instance's proxy, e.g.
    curl -s -x http://127.0.0.1:<proxy> http://127.0.0.1:<PORT>/ansi

Paths:
  /long      one 20 000-char line, no spaces, then a 5 000-char header value
  /binary    PNG magic + all 256 byte values repeated (application/octet-stream)
  /ansi      text/plain body full of terminal escapes: SGR colours, cursor
             moves, clear screen, OSC 0 title set, OSC 8 hyperlink, OSC 52
             clipboard write, BEL, CR overwrite, backspaces, DEL, C1 CSI (0x9b)
  /ansihdr   the same kinds of escapes inside a response header value and the
             reason phrase
  /wide      CJK, emoji with ZWJ and variation selectors, combining marks,
             RTL override (U+202E), zero-width chars, tabs
  /badutf    invalid UTF-8 and lone surrogate-like bytes in an "utf-8" body
  /json      deeply nested, long-key JSON on one line
  /huge      3 MiB of text
  /slow      waits 6 s before answering (loading state)
  /hang      sends headers, then stalls 60 s
  /reset     closes the connection without answering (error state)
  /empty     204, no body
  /setcookie many long Set-Cookie headers
  anything else: small HTML page; the request path/query is reflected, so a
  hostile request line shows up in a response as well.
"""
import socket
import sys
import threading
import time

ESC = b"\x1b"

ANSI_BODY = b"".join([
    b"plain line before\r\n",
    ESC + b"[31;1mRED BOLD" + ESC + b"[0m normal\r\n",
    ESC + b"[2J" + ESC + b"[H" + b"CLEARED-SCREEN-MARKER\r\n",
    ESC + b"[10;10H" + b"CURSOR-MOVED-MARKER\r\n",
    ESC + b"]0;HEXE-AUDIT-TITLE-PWNED\x07" + b"after-osc0\r\n",
    ESC + b"]8;;http://evil.invalid/\x07LINK-TEXT" + ESC + b"]8;;\x07\r\n",
    ESC + b"]52;c;SEVYRS1BVURJVC1DTElQQk9BUkQ=\x07" + b"after-osc52\r\n",
    b"bell\x07bell\r\n",
    b"visible-before\rOVERWRITTEN-BY-CR\r\n",
    b"abc\x08\x08\x08XYZ backspaced\r\n",
    b"del\x7fdel nul\x00nul\r\n",
    b"c1-csi \x9b31mC1-RED\x9b0m\r\n",
    ESC + b"[?1049l" + b"ALT-SCREEN-EXIT-MARKER\r\n",
    ESC + b"[?1000l" + ESC + b"[?25l" + b"MOUSE-OFF-CURSOR-HIDE-MARKER\r\n",
    b"plain line after\r\n",
])

WIDE_BODY = (
    "ASCII start\n"
    "CJK: 漢字かなカナ한국어 全角ＡＢＣ　全角スペース\n"
    "Emoji: 😀 👨‍👩‍👧‍👦 🏳️‍🌈 👍🏽 ❤️ ✈︎ 🇩🇪🇯🇵\n"
    "Combining: é ǟ Z͑ͫ̓ͪ̂ͫ̽͏̴̙̤ ñ\n"
    "RTL override: abc‮gnp.exe‬ end   Hebrew: שלום עולם   Arabic: مرحبا بالعالم\n"
    "Zero width: a​b‌c‍d﻿e  soft-hyphen: co­op\n"
    "Tabs:\ta\tbb\tccc\tdddd\n"
    "Box: ┌─┬─┐ │ │ │ └─┴─┘ ━┃ ▁▂▃▄▅▆▇█ ⣿⣤⣀\n"
    + "寬" * 300 + "\n"
    + "😀" * 150 + "\n"
).encode("utf-8")


def response(status, headers, body, reason=b"OK"):
    head = b"HTTP/1.1 " + str(status).encode() + b" " + reason + b"\r\n"
    hs = list(headers) + [(b"Content-Length", str(len(body)).encode()), (b"Connection", b"close")]
    for k, v in hs:
        head += k + b": " + v + b"\r\n"
    return head + b"\r\n" + body


def handle(conn):
    try:
        conn.settimeout(10)
        data = b""
        while b"\r\n\r\n" not in data and len(data) < 65536:
            chunk = conn.recv(4096)
            if not chunk:
                break
            data += chunk
        line = data.split(b"\r\n", 1)[0]
        parts = line.split(b" ")
        path = parts[1] if len(parts) > 1 else b"/"
        p = path.split(b"?", 1)[0]
        txt = (b"Content-Type", b"text/plain; charset=utf-8")
        if p == b"/long":
            out = response(200, [txt, (b"X-Long", b"h" * 5000)], b"L" * 20000 + b"\nshort line\n")
        elif p == b"/binary":
            body = b"\x89PNG\r\n\x1a\n" + bytes(range(256)) * 16
            out = response(200, [(b"Content-Type", b"application/octet-stream")], body)
        elif p == b"/ansi":
            out = response(200, [txt], ANSI_BODY)
        elif p == b"/ansihdr":
            out = response(
                200,
                [txt, (b"X-Evil", ESC + b"[31mRED-HDR" + ESC + b"[0m" + ESC + b"]0;HDR-TITLE\x07 \x08\x08 tail"),
                 (b"Server", b"srv" + ESC + b"[2J" + ESC + b"[H")],
                b"see headers\n",
                reason=b"O" + ESC + b"[41mK",
            )
        elif p == b"/wide":
            out = response(200, [txt, (b"X-Wide", "漢字😀é‮abc".encode())], WIDE_BODY)
        elif p == b"/badutf":
            out = response(200, [txt], b"ok \xff\xfe\xc3\x28 \xed\xa0\x80 \xf0\x28\x8c\x28 \xc0\xaf end\n")
        elif p == b"/json":
            body = b'{"' + b"k" * 400 + b'":' + b"[" * 60 + b'{"a":"' + b"v" * 3000 + b'","n":1e400,"u":"\\u202e\\u0000\\ud83d"}' + b"]" * 60 + b"}"
            out = response(200, [(b"Content-Type", b"application/json")], body)
        elif p == b"/huge":
            out = response(200, [txt], (b"0123456789abcdef" * 64 + b"\n") * 3072)
        elif p == b"/slow":
            time.sleep(6)
            out = response(200, [txt], b"slow but fine\n")
        elif p == b"/hang":
            conn.sendall(b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 1000\r\n\r\npartial")
            time.sleep(60)
            return
        elif p == b"/reset":
            conn.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, b"\x01\x00\x00\x00\x00\x00\x00\x00")
            return
        elif p == b"/empty":
            out = b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n"
        elif p == b"/setcookie":
            hs = [(b"Set-Cookie", b"c%d=" % i + b"v" * 300 + b"; Path=/; HttpOnly") for i in range(40)]
            out = response(200, hs + [txt], b"cookies\n")
        else:
            body = b"<html><head><title>audit origin</title></head><body><h1>ok</h1><p>you asked for " + path[:2000] + b"</p></body></html>\n"
            out = response(200, [(b"Content-Type", b"text/html; charset=utf-8")], body)
        conn.sendall(out)
    except OSError:
        pass
    finally:
        try:
            conn.close()
        except OSError:
            pass


def main():
    port = int(sys.argv[1])
    srv = socket.socket()
    srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    srv.bind(("127.0.0.1", port))
    srv.listen(64)
    print(f"hostile origin on 127.0.0.1:{port}", flush=True)
    while True:
        conn, _ = srv.accept()
        threading.Thread(target=handle, args=(conn,), daemon=True).start()


if __name__ == "__main__":
    main()
