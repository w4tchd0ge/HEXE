"""R3: for each forced protocol, show each benign picture; validate escapes; check no raw bytes leak; quit cleanup."""
import os, base64, zlib
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "r3lib.py")).read())
protos = sys.argv[1].split(",")
names = ["ok.png", "ok.jpg", "anim.gif", "ok.webp", "ok.bmp", "ok.ico", "alpha.png", "shapes.svg", "text.svg", "big3000.png", "fav16.png", "rgba.ico"]
LEAK = [b"\x89PNG", b"IHDR", b"GIF89a", b"JFIF", b"RIFF", b"WEBPVP8", b"<svg", b"ok.jpg", b"anim.gif", b"ok.webp", b"ok.bmp", b"ok.ico", b"alpha.png", b"big3000", b"fav16"]


def kitty_check(seg):
    out = []
    ms = list(re.finditer(rb"\x1b_G([^;\x1b]*)(?:;([^\x1b]*))?\x1b\\", seg))
    cmds = [(dict(kv.split(b"=", 1) for kv in m.group(1).split(b",") if b"=" in kv), m.group(2) or b"") for m in ms]
    # group transmissions: starts with a=T
    cur = None
    for k, pl in cmds:
        if k.get(b"a") == b"T":
            cur = [k, bytearray(pl)]; fin = k.get(b"m") != b"1"
            if fin: out.append(cur); cur = None
        elif cur is not None and b"a" not in k:
            cur[1] += pl
            if k.get(b"m") != b"1": out.append(cur); cur = None
    bad = []
    for k, pl in out:
        try:
            raw = zlib.decompress(base64.b64decode(bytes(pl), validate=True))
            ok = len(raw) == int(k[b"s"]) * int(k[b"v"]) * 3 and k.get(b"f") == b"24"
        except Exception as e:
            ok = False; raw = repr(e)
        if not ok: bad.append((k, str(raw)[:60]))
    dels = [m.group(0) for m in re.finditer(rb"\x1b_Ga=d[^\x1b]*\x1b\\", seg)]
    return len(out), bad, dels, cur is None


def it2_check(seg):
    res = []
    for m in re.finditer(rb"\x1b\]1337;File=([^:\x07\x1b]*):([A-Za-z0-9+/=]*)(\x07|\x1b\\)", seg):
        try:
            d = base64.b64decode(m.group(2), validate=True); ok = d[:8] == b"\x89PNG\r\n\x1a\n"
        except Exception: ok = False
        res.append((m.group(1)[:70], ok))
    return res


def sixel_check(seg):
    res = []
    for m in re.finditer(rb"\x1bP([0-9;]*)q(.*?)\x1b\\", seg, re.S):
        body = m.group(2)
        ok = all(0x21 <= c <= 0x7e for c in body)
        res.append((m.group(1), len(body), ok, body[:30]))
    return res


for proto in protos:
    print("=" * 10, proto)
    s = boot(paths=["/" + n for n in names], rows=40, cols=120, extra_cfg='[render]\nprotocol = "%s"\n' % proto)
    sel(s, 0); s.send(ALT_R, 1.5)
    for i, n in enumerate(names):
        n0 = len(s.raw)
        if i: sel(s, i)
        s.pump(1.8)
        seg = s.raw[n0:]
        foot = [l[60:] for l in s.sc.lines() if "px ·" in l]
        info = ""
        if proto == "kitty": info = kitty_check(seg)
        elif proto == "iterm2": info = it2_check(seg)
        elif proto == "sixel": info = sixel_check(seg)
        leaks = [p for p in LEAK if p in seg and not (p.endswith((b".jpg", b".gif", b".webp", b".bmp", b".ico", b".png")) )]
        # file names shown by the history table redraw are legitimate only if table changed; report anyway
        print(n, "|", foot[:1], "|", str(info)[:260], "| leaks", leaks, "| ctl", s.sc.ctl)
    # palette over a picture, switch tab
    n0 = len(s.raw); sel(s, 0); s.pump(1.5)
    n1 = len(s.raw); s.send(b"\x1b[112;6u" if False else b"\x10", 0.1)
    s.send(b"\x1b[80;6u", .8)  # ctrl+shift+p (kitty kbd) -- may not be enabled
    seg = s.raw[n1:]
    print("palette: deletes", re.findall(rb"\x1b_Ga=d[^\x1b]*\x1b\\", seg)[:3], "|", [l for l in s.sc.lines() if "alette" in l][:2])
    s.send(b"\x1b", .6)
    # quit via ctrl+q then confirm
    s.send(b"\x11", .6)
    lines = s.sc.lines()
    q = [i for i, l in enumerate(lines) if "[ Quit ]" in l]
    nq = len(s.raw)
    if q:
        x = lines[q[0]].index("[ Quit ]") + 3; s.click(x, q[0] + 1, t=.2)
    t = time.time()
    while s.alive() and time.time() - t < 6: s.pump(.1)
    tail = s.raw[nq:]
    print("quit: alive", s.alive(), "kitty a=d,d=A:", b"\x1b_Ga=d,d=A" in tail, "| alt-screen off:", b"\x1b[?1049l" in tail, "| tail deletes:", re.findall(rb"\x1b_Ga=d[^\x1b]*\x1b\\", tail)[:3])
    s.kill()
