#!/usr/bin/env python3
"""H3: modified underline per colour depth, mouse, menus, palette, clear."""
import sys, os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "h3lib.py")).read())

A = "GET /account?id=17 HTTP/1.1\r\nHost: shop.test\r\nCookie: s=abc123\r\n\r\n"
B = "GET /account?id=18 HTTP/1.1\r\nHost: shop.test\r\nCookie: s=zz9\r\nX-Extra: 1\r\n\r\n"


def setup(**kw):
    s = S(24, 80, **kw)
    s.send(ALT("8"), .6); s.click(5, 4)
    s.paste(A); s.paste(B); s.send(ALT("w"), .6)
    return s


def marks(s, word, row_pat):
    """attrs of the cells of `word` on the first screen line containing row_pat in the left diff"""
    for y, l in enumerate(s.sc.lines()):
        if y >= 10 and row_pat in l:
            x = l.find(word)
            return [(c.ch, c.fg, c.bg, sorted(c.at)) for c in s.sc.g[y][x:x + len(word)]]
    return None


for name, kw in [("truecolor", dict(colorterm="truecolor")), ("256", dict(term="xterm-256color")),
                 ("16", dict(term="xterm", env={"TERM": "xterm"})), ("nocolor", dict(env={"NO_COLOR": "1"}))]:
    s = setup(**kw)
    m = marks(s, "17", "id=")
    m2 = marks(s, "abc123", "Cookie")
    ok = bool(m) and all("ul" in c[3] for c in m)
    check("modified underlined (%s)" % name, ok, (m, m2))
    if os.environ.get("V"): print(name, m, m2)
    # right pane: extra header = Added, expect not underline (solid fill / rev)
    s.send(RIGHT_ALT, .3); s.send(RIGHT_ALT, .3); s.send(RIGHT_ALT, .3)
    print(name, "bar:", [l for l in s.sc.lines() if "Compare:" in l])
    ex = None
    for y, l in enumerate(s.sc.lines()):
        if "X-Extra" in l:
            x = l.rfind("X-Extra"); ex = [(c.ch, c.fg, c.bg, sorted(c.at)) for c in s.sc.g[y][x:x + 3]]
    print(name, "added:", ex)
    s.kill()
