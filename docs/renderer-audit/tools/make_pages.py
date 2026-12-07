#!/usr/bin/env python3
"""Generate the audit test pages into tools/pages/ (deterministic).

Every page carries the same aspect marker: a 120x120 CSS px magenta (#ff00ff)
square at top-right (top:8px; right:8px) with an 80 px white circle inside. The
capture step finds its bounding box to measure aspect ratio and scale.
"""
import os
import random
import sys

from PIL import Image, ImageDraw, ImageFont

OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "pages")
HDR = ('<div id="aspect" style="position:absolute;top:8px;right:8px;width:120px;'
       'height:120px;background:#ff00ff;"><div style="margin:20px;width:80px;height:80px;'
       'border-radius:50%;background:#ffffff"></div></div>')
LOREM = ("Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor "
         "incididunt ut labore et dolore magna aliqua. Ut enim ad minim veniam, quis nostrud "
         "exercitation ullamco laboris nisi ut aliquip ex ea commodo consequat.")


def text():
    paras = "\n".join(f"<p>Paragraph {i}. {LOREM}</p>" for i in range(1, 7))
    return f"""<!doctype html><html><head><meta charset="utf-8"><title>Audit text article</title>
<style>body{{font-family:"DejaVu Serif",Georgia,serif;font-size:16px;line-height:1.5;margin:24px;max-width:900px;color:#222;background:#fff}}
h1{{font-family:"DejaVu Sans",sans-serif;font-size:32px;margin-right:140px}}h2{{font-size:22px}}.small{{font-size:12px;color:#555}}.grey{{color:#999}}.tiny{{font-size:10px}}</style></head><body>
{HDR}
<h1>The Quiet Art of Reading Pixels</h1>
<p class="small">By A. Auditor · 29 November 2026 · 6 min read</p>
<h2>1. Introduction</h2>
<p>Sphinx of black quartz, judge my vow. The quick brown fox jumps over the lazy dog 0123456789. Pack my box with five dozen liquor jugs. How vexingly quick daft zebras jump! This paragraph is body text at sixteen CSS pixels in a serif face, the size most articles use.</p>
<p>Il1|O0 rn/m cl/d vv/w: glyph pairs that blur together first when a picture is scaled down: Illinois, modern, clock, wvvw, 1lI1lI, O0O0O0.</p>
<h2>2. Small and light text</h2>
<p class="small">Twelve pixel caption text in mid grey (#555): The five boxing wizards jump quickly over 42 lazy dogs.</p>
<p class="grey">Light grey (#999) body text, a common secondary colour: Jackdaws love my big sphinx of quartz.</p>
<p class="tiny">Ten pixel footnote: Bright vixens jump; dozy fowl quack. 9876543210.</p>
<h2>3. Links and emphasis</h2>
<p><a href="#">An underlined blue link</a>, <b>bold text</b>, <i>italic text</i>, <code>monospace code()</code>, and <mark>highlighted text</mark>.</p>
<ul><li>First bullet point with a few words</li><li>Second bullet point, slightly longer than the first one</li><li>Third bullet</li></ul>
<blockquote style="border-left:4px solid #ccc;margin-left:0;padding-left:12px;color:#444">A blockquote in dark grey. Waltz, bad nymph, for quick jigs vex.</blockquote>
<h2>4. More body</h2>
{paras}
<p><b>END OF ARTICLE</b></p>
</body></html>"""


def table():
    random.seed(7)
    st = ["OK", "WARN", "FAIL", "OK", "OK", "SKIP"]
    col = {"OK": "#1a7f37", "WARN": "#9a6700", "FAIL": "#cf222e", "SKIP": "#6e7781"}
    rows = []
    for i in range(40):
        s = random.choice(st)
        rows.append(
            f'<tr><td>{i+1:03d}</td><td>api-{random.randint(100,999)}.internal</td>'
            f'<td>/v1/users/{random.randint(1000,9999)}</td>'
            f'<td>{random.choice(["GET","POST","PUT","DELETE"])}</td><td>{random.randint(100,599)}</td>'
            f'<td>{random.randint(1,9999)} ms</td><td>{random.randint(10,99999)} B</td>'
            f'<td><span class="b" style="background:{col[s]}">{s}</span></td></tr>')
    return f"""<!doctype html><html><head><meta charset="utf-8"><title>Audit dashboard</title>
<style>body{{font-family:"DejaVu Sans",sans-serif;font-size:12px;margin:12px;background:#f6f8fa;color:#24292f}}
.cards{{display:flex;gap:10px;margin:0 140px 12px 0}}.card{{flex:1;background:#fff;border:1px solid #d0d7de;border-radius:6px;padding:8px}}.card b{{font-size:22px;display:block}}
table{{border-collapse:collapse;width:100%;background:#fff}}th,td{{border:1px solid #d0d7de;padding:2px 6px;text-align:left;white-space:nowrap}}th{{background:#eaeef2}}tr:nth-child(even) td{{background:#f6f8fa}}
.b{{color:#fff;border-radius:8px;padding:0 6px;font-size:11px}}.grad{{height:24px;background:linear-gradient(90deg,#000,#fff);margin:8px 140px 8px 0}}.grad2{{height:24px;background:linear-gradient(90deg,#0969da,#cf222e);margin:0 140px 8px 0}}</style></head><body>
{HDR}
<h2 style="margin:4px 0">Service dashboard</h2>
<div class="cards"><div class="card">Requests<b>1,284,330</b></div><div class="card">Errors<b style="color:#cf222e">2.31%</b></div><div class="card">p95 latency<b>412 ms</b></div><div class="card">Hosts<b>87</b></div></div>
<div class="grad"></div><div class="grad2"></div>
<table><tr><th>#</th><th>Host</th><th>Path</th><th>Method</th><th>Status</th><th>Time</th><th>Size</th><th>State</th></tr>
{''.join(rows)}</table><p>END OF TABLE</p></body></html>"""


def login():
    return f"""<!doctype html><html><head><meta charset="utf-8"><title>Audit login</title>
<style>body{{font-family:"DejaVu Sans",sans-serif;background:#eef1f5;margin:0}}.box{{width:340px;margin:60px auto;background:#fff;border-radius:8px;box-shadow:0 2px 12px rgba(0,0,0,.15);padding:28px}}
label{{display:block;font-size:13px;color:#444;margin:12px 0 4px}}input{{width:100%;box-sizing:border-box;padding:8px;border:1px solid #bbb;border-radius:4px;font-size:14px}}
button{{margin-top:18px;width:100%;padding:10px;background:#0969da;color:#fff;border:0;border-radius:4px;font-size:15px}}.f{{font-size:12px;color:#888;text-align:center;margin-top:14px}}</style></head><body>
{HDR}
<div class="box"><h2 style="margin-top:0">Sign in to Example</h2>
<form><label for="u">Username or email</label><input id="u" value="alice@example.test"><label for="p">Password</label><input id="p" type="password" value="secret123">
<label style="display:flex;gap:6px;align-items:center"><input type="checkbox" checked style="width:auto">Remember me</label><button type="button">Sign in</button></form>
<p class="f">Forgot password? · Create account</p></div></body></html>"""


def image():
    return f"""<!doctype html><html><head><meta charset="utf-8"><title>Audit image</title>
<style>body{{font-family:"DejaVu Sans",sans-serif;margin:16px;background:#fff}}img{{max-width:100%;display:block}}</style></head><body>
{HDR}
<h2>Photo page</h2><p>The picture below is 1600x1000 and must come from history.</p>
<img src="/photo.png" alt="test photo"><p>Caption under the photo: 12 colour bars, a grey ramp and fine text.</p></body></html>"""


def long():
    secs = "\n".join(
        f'<div class="s"><b>MARK y={i}000 px</b>: section {i+1} of 22. Text continues below.'
        f'<p style="font-size:14px">Lorem ipsum dolor sit amet {i}, consectetur adipiscing elit.</p></div>'
        for i in range(22))
    return f"""<!doctype html><html><head><meta charset="utf-8"><title>Audit long</title>
<style>body{{font-family:"DejaVu Sans",sans-serif;margin:0;background:#fff}}.s{{height:1000px;border-top:4px solid #000;box-sizing:border-box;padding:10px;font-size:20px}}.s:nth-child(odd){{background:#eef}}</style></head><body>
{HDR}
{secs}
<p>END OF LONG PAGE (y=22000)</p></body></html>"""


def dark():
    paras = "\n".join(f"<p>Dark paragraph {i}. {LOREM}</p>" for i in range(1, 4))
    return f"""<!doctype html><html><head><meta charset="utf-8"><title>Audit dark</title>
<style>body{{font-family:"DejaVu Sans",sans-serif;background:#0d1117;color:#c9d1d9;margin:24px;font-size:15px;line-height:1.5}}h1{{color:#f0f6fc;margin-right:140px}}a{{color:#58a6ff}}.muted{{color:#8b949e}}
pre{{background:#161b22;border:1px solid #30363d;padding:12px;border-radius:6px;font-family:"DejaVu Sans Mono",monospace;font-size:13px;color:#e6edf3}}.k{{color:#ff7b72}}.s{{color:#a5d6ff}}.c{{color:#8b949e}}</style></head><body>
{HDR}
<h1>Dark mode notes</h1><p>Light text on a near-black background (#0d1117). <a href="#">A blue link</a>. The quick brown fox jumps over the lazy dog.</p>
<p class="muted">Muted grey text (#8b949e): Sphinx of black quartz, judge my vow. 0123456789</p>
<pre><span class="k">fn</span> main() {{
    <span class="c">// a comment in grey</span>
    <span class="k">let</span> greeting = <span class="s">"hello, renderer"</span>;
    println!(<span class="s">"{{}}"</span>, greeting);
}}</pre>
<p>Subtle panels: <span style="background:#161b22;padding:2px 6px">#161b22</span> <span style="background:#21262d;padding:2px 6px">#21262d</span> <span style="background:#30363d;padding:2px 6px">#30363d</span></p>
{paras}
<p>END OF DARK PAGE</p></body></html>"""


# run 5: a page without any background (transparent html/body, rgba panels, an alpha PNG) and a
# page wider than the viewport (horizontal overflow: a 2400 px banner, a nowrap line, a wide table)
def transparent():
    return f"""<!doctype html><html><head><meta charset="utf-8"><title>Audit transparent</title>
<style>html,body{{background:transparent}}body{{font-family:"DejaVu Sans",sans-serif;font-size:15px;margin:24px;color:#333}}h1{{margin-right:140px}}
.p{{padding:10px;margin:10px 140px 10px 0;border-radius:6px}}</style></head><body>
{HDR}
<h1>No background here</h1>
<p>This page sets no background colour on html or body (transparent). The quick brown fox jumps over the lazy dog 0123456789.</p>
<div class="p" style="background:rgba(0,0,0,.08)">rgba(0,0,0,.08) panel: Sphinx of black quartz, judge my vow.</div>
<div class="p" style="background:rgba(9,105,218,.25)">rgba(9,105,218,.25) panel: Pack my box with five dozen liquor jugs.</div>
<div class="p" style="background:rgba(207,34,46,.5);color:#fff">rgba(207,34,46,.5) panel with white text.</div>
<p>An alpha gradient: <span style="display:inline-block;width:300px;height:24px;background:linear-gradient(90deg,rgba(0,0,0,0),rgba(0,0,0,1))"></span></p>
<p style="color:rgba(0,0,0,.45)">Text at 45 % alpha black: Jackdaws love my big sphinx of quartz.</p>
<p>END OF TRANSPARENT PAGE</p></body></html>"""


def wide():
    cells = "".join(f"<th>column {i:02d}</th>" for i in range(1, 31))
    row = "".join(f"<td>r{{r}}c{i:02d} value</td>" for i in range(1, 31))
    rows = "".join("<tr>" + row.replace("{r}", str(r)) + "</tr>" for r in range(1, 13))
    return f"""<!doctype html><html><head><meta charset="utf-8"><title>Audit wide</title>
<style>body{{font-family:"DejaVu Sans",sans-serif;font-size:14px;margin:16px;background:#fff;color:#222}}
.banner{{width:2400px;height:60px;background:linear-gradient(90deg,#0969da,#1a7f37 50%,#cf222e);color:#fff;font-size:20px;line-height:60px;padding-left:10px;box-sizing:border-box}}
table{{border-collapse:collapse}}th,td{{border:1px solid #bbb;padding:2px 6px;white-space:nowrap}}th{{background:#eee}}</style></head><body>
{HDR}
<h1 style="margin-right:140px">Wider than the viewport</h1>
<p>The banner below is 2400 CSS px wide; the line under it does not wrap; the table has 30 columns.</p>
<div class="banner">LEFT EDGE of a 2400 px banner ......................................................................................................................................................... RIGHT END x=2400</div>
<p style="white-space:nowrap">NOWRAP LINE START: The quick brown fox jumps over the lazy dog, again and again and again and again and again and again and again and again and again and again, until the far right end: NOWRAP LINE END</p>
<table><tr>{cells}</tr>{rows}</table>
<p>END OF WIDE PAGE</p></body></html>"""


# run 6: pages of a fixed laid-out width (3000 / 20 000 CSS px), and one that is wide AND long.
# Column labels every 250 px ("x=1250") so a pan position can be read off the picture; the
# left and right edges carry big LEFT EDGE / RIGHT EDGE labels.
def wide_n(width, height=None, title="wide"):
    cols = "".join(
        f'<div style="position:absolute;left:{x}px;top:150px;width:248px;height:90px;'
        f'background:{["#dbeafe", "#dcfce7", "#fee2e2", "#fef9c3"][(x // 250) % 4]};'
        f'border-left:2px solid #222;font-size:18px;padding:4px;box-sizing:border-box">'
        f'x={x}<br><span style="font-size:13px">col {x // 250:03d} The quick brown fox</span></div>'
        for x in range(0, width, 250))
    rows = ""
    if height:
        rows = "".join(
            f'<div style="position:absolute;left:0;top:{y}px;width:{width}px;height:40px;'
            f'border-top:2px solid #888;font-size:16px;white-space:nowrap">'
            + "".join(f'<span style="position:absolute;left:{x + 6}px">y={y} x={x}</span>'
                      for x in range(0, width, 1000)) + "</div>"
            for y in range(400, height - 100, 500))
    h = height or 900
    return f"""<!doctype html><html><head><meta charset="utf-8"><title>Audit {title}</title>
<style>html,body{{margin:0;background:#fff;color:#222;font-family:"DejaVu Sans",sans-serif}}
.page{{position:relative;width:{width}px;height:{h}px}}</style></head><body>
{HDR}
<div class="page">
<h1 style="position:absolute;left:16px;top:10px;margin:0;font-size:30px">LEFT EDGE · {width} px wide page</h1>
<p style="position:absolute;left:16px;top:60px;margin:0;font-size:16px;white-space:nowrap">Body text at 16 px: Sphinx of black quartz, judge my vow. 0123456789 Il1|O0</p>
<div style="position:absolute;left:{width - 330}px;top:10px;font-size:30px;white-space:nowrap">RIGHT EDGE ▶|</div>
<div style="position:absolute;left:{width - 330}px;top:60px;font-size:16px;white-space:nowrap">x={width} end of the page</div>
{cols}
<table style="position:absolute;left:16px;top:270px;border-collapse:collapse;font-size:14px">
<tr>{"".join(f'<th style="border:1px solid #bbb;padding:2px 6px;white-space:nowrap">column {i:02d}</th>' for i in range(1, 25))}</tr>
{"".join("<tr>" + "".join(f'<td style="border:1px solid #bbb;padding:2px 6px;white-space:nowrap">r{r}c{i:02d}</td>' for i in range(1, 25)) + "</tr>" for r in range(1, 5))}
</table>
{rows}
<p style="position:absolute;left:16px;top:{h - 40}px;margin:0">END OF {title.upper()} PAGE</p>
</div></body></html>"""


def photo(path):
    W, H = 1600, 1000
    im = Image.new("RGB", (W, H))
    d = ImageDraw.Draw(im)
    for y in range(500):
        d.line([(0, y), (W, y)], fill=(int(40 + y * 0.3), int(90 + y * 0.25), int(200 - y * 0.1)))
    bars = [(255, 0, 0), (255, 128, 0), (255, 255, 0), (128, 255, 0), (0, 255, 0), (0, 255, 128),
            (0, 255, 255), (0, 128, 255), (0, 0, 255), (128, 0, 255), (255, 0, 255), (255, 0, 128)]
    bw = W // 12
    for i, c in enumerate(bars):
        d.rectangle([i * bw, 500, (i + 1) * bw, 700], fill=c)
    for x in range(W):
        g = int(x * 255 / (W - 1))
        d.line([(x, 700), (x, 800)], fill=(g, g, g))
    d.rectangle([0, 800, W, H], fill=(250, 250, 245))
    try:
        f = ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", 28)
        f2 = ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", 14)
    except OSError:
        f = f2 = ImageFont.load_default()
    d.text((40, 820), "PHOTO 1600x1000 - large text line", fill=(0, 0, 0), font=f)
    d.text((40, 870), "fine 14px text inside the image: The quick brown fox jumps over the lazy dog 0123456789",
           fill=(0, 0, 0), font=f2)
    d.ellipse([1200, 100, 1450, 350], fill=(255, 240, 180))
    im.save(path)


def main():
    os.makedirs(OUT, exist_ok=True)
    for name, fn in [("text", text), ("table", table), ("login", login), ("image", image),
                     ("long", long), ("dark", dark),
                     ("transparent", transparent), ("wide", wide),
                     # run 6
                     ("wide3k", lambda: wide_n(3000, title="wide3k")),
                     ("wide20k", lambda: wide_n(20000, title="wide20k")),
                     ("widelong", lambda: wide_n(3000, 20000, title="widelong"))]:
        with open(os.path.join(OUT, name + ".html"), "w", encoding="utf-8") as fh:
            fh.write(fn())
    photo(os.path.join(OUT, "photo.png"))
    print("pages written to", OUT, file=sys.stderr)


if __name__ == "__main__":
    main()
