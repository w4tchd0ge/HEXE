#!/usr/bin/env python3
"""H3 Comparer smoke: paste items, compare, step, hex, mouse, clear."""
import sys
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "h3lib.py")).read())

s = S(24, 80)
s.send(ALT("8"), .6)
s.show("comparer empty 80x24")
check("empty state", s.has("Nothing to compare yet"))
# focus item 1 list by click and paste
s.click(5, 4)
s.paste("GET /account?id=17 HTTP/1.1\r\nHost: shop.test\r\nCookie: s=abc123\r\n\r\n")
s.paste("GET /account?id=18 HTTP/1.1\r\nHost: shop.test\r\nCookie: s=zz9\r\n\r\n")
s.show("after two pastes")
check("added toast/rows", s.has("#1") and s.has("#2"))
s.send(ALT("w"), .6)
s.show("after alt+w")
check("stepper shown", bool(s.find(r"\d+/\d+")))
s.send(RIGHT_ALT, .4); s.show("alt+right")
s.send(LEFT_ALT, .4); s.show("alt+left")
s.send(ALT("t"), .4); s.show("hex")
s.send(ALT("t"), .4)
s.send(ALT("b"), .6); s.show("bytes")
s.kill()
