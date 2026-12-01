import html, re, sys, json, os

CAP = sys.argv[1]          # docs/design/captures
RED = sys.argv[2]          # docs/design/REDESIGN.md
OUT = sys.argv[3]          # output html

DARK16 = ['#1c1c1c', '#cc4b4b', '#4ea25c', '#c9a227', '#4a7fd6', '#b05fc0', '#3aa6b5', '#c8c8c8',
          '#6b6b6b', '#ff6b6b', '#6fdc7f', '#f5d76e', '#79a8ff', '#e08ff0', '#66d9e8', '#ffffff']
LIGHT16 = ['#000000', '#b42121', '#1c7a2e', '#8a6d00', '#1f4fbf', '#9c2aa8', '#0b7a86', '#6e6e6e',
           '#8a8a8a', '#d43c3c', '#2e9a43', '#a88a00', '#3a6fe0', '#c04fcf', '#1a96a3', '#3a3a3a']

def c256(n, pal):
    if n < 16:
        return pal[n]
    if n >= 232:
        v = 8 + 10 * (n - 232)
        return '#%02x%02x%02x' % (v, v, v)
    n -= 16
    lv = [0, 95, 135, 175, 215, 255]
    return '#%02x%02x%02x' % (lv[n // 36], lv[(n // 6) % 6], lv[n % 6])

def ansi_to_html(text, light=False):
    pal = LIGHT16 if light else DARK16
    dfg, dbg = ('#1f1f1f', '#fafafa') if light else ('#d0d0d0', '#141414')
    out = []
    st = dict(fg=None, bg=None, b=False, d=False, i=False, u=False, r=False)
    buf = []

    def flush():
        if not buf:
            return
        s = ''.join(buf)
        buf.clear()
        fg, bg = st['fg'], st['bg']
        if st['r']:
            fg, bg = (bg or dbg), (fg or dfg)
        css = []
        if fg:
            css.append('color:' + fg)
        if bg:
            css.append('background:' + bg)
        if st['b']:
            css.append('font-weight:700')
        if st['d']:
            css.append('opacity:.6')
        if st['i']:
            css.append('font-style:italic')
        if st['u']:
            css.append('text-decoration:underline')
        e = html.escape(s)
        out.append('<span style="%s">%s</span>' % (';'.join(css), e) if css else e)

    i = 0
    while i < len(text):
        ch = text[i]
        if ch == '\x1b' and i + 1 < len(text) and text[i + 1] == '[':
            j = i + 2
            while j < len(text) and not text[j].isalpha():
                j += 1
            if j < len(text) and text[j] == 'm':
                flush()
                params = [p for p in text[i + 2:j].split(';')]
                params = [int(p) if p.isdigit() else 0 for p in params] or [0]
                k = 0
                while k < len(params):
                    p = params[k]
                    if p == 0:
                        st.update(fg=None, bg=None, b=False, d=False, i=False, u=False, r=False)
                    elif p == 1: st['b'] = True
                    elif p == 2: st['d'] = True
                    elif p == 3: st['i'] = True
                    elif p == 4: st['u'] = True
                    elif p == 7: st['r'] = True
                    elif p == 22: st['b'] = st['d'] = False
                    elif p == 23: st['i'] = False
                    elif p == 24: st['u'] = False
                    elif p == 27: st['r'] = False
                    elif 30 <= p <= 37: st['fg'] = pal[p - 30]
                    elif 90 <= p <= 97: st['fg'] = pal[p - 90 + 8]
                    elif 40 <= p <= 47: st['bg'] = pal[p - 40]
                    elif 100 <= p <= 107: st['bg'] = pal[p - 100 + 8]
                    elif p == 39: st['fg'] = None
                    elif p == 49: st['bg'] = None
                    elif p in (38, 48) and k + 1 < len(params):
                        key = 'fg' if p == 38 else 'bg'
                        if params[k + 1] == 2 and k + 4 < len(params):
                            st[key] = '#%02x%02x%02x' % tuple(params[k + 2:k + 5]); k += 4
                        elif params[k + 1] == 5 and k + 2 < len(params):
                            st[key] = c256(params[k + 2], pal); k += 2
                    k += 1
            i = j + 1
            continue
        if ch == '\n':
            flush()
            out.append('\n')
        else:
            buf.append(ch)
        i += 1
    flush()
    return ''.join(out), dfg, dbg

def cap(stem, light=False):
    p = os.path.join(CAP, stem + '.ansi')
    body, fg, bg = ansi_to_html(open(p, encoding='utf-8').read(), light)
    return '<pre class="term" style="color:%s;background:%s">%s</pre>' % (fg, bg, body)

# ---- mockups from REDESIGN.md, coloured roughly with graphite roles ----
G = dict(bg='#16181d', surface='#22252c', border='#4a505c', accent='#ff8c42', text='#d8dce3', muted='#8f96a3',
         dis='#737a86', danger='#f47067', warn='#e8b339', ok='#5fb86c', info='#6cb6ff', kw='#dcbdfb', sel='#33415a')

def colour_mock(block):
    lines = block.split('\n')
    res = []
    for n, line in enumerate(lines):
        e = html.escape(line)
        e = re.sub(r'(━+|[┏┓┗┛┃]|▸)', lambda m: '<span style="color:%s;font-weight:700">%s</span>' % (G['accent'], m.group(1)), e)
        e = re.sub(r'(?<![━])(─+|│|┄)', lambda m: '<span style="color:%s">%s</span>' % (G['border'], m.group(1)), e)
        e = re.sub(r'\b(2\d\d)\b', r'<span style="color:%s;font-weight:700">\1</span>' % G['ok'], e)
        e = re.sub(r'\b(3\d\d)\b', r'<span style="color:%s;font-weight:700">\1</span>' % G['info'], e)
        e = re.sub(r'\b(4\d\d)\b', r'<span style="color:%s;font-weight:700">\1</span>' % G['warn'], e)
        e = re.sub(r'\b(5\d\d|ERR)\b', r'<span style="color:%s;font-weight:700">\1</span>' % G['danger'], e)
        e = re.sub(r'\b(HIGH|CRIT)\b', r'<span style="color:%s;font-weight:700">\1</span>' % G['danger'], e)
        e = re.sub(r'\b(MED)\b', r'<span style="color:%s;font-weight:700">\1</span>' % G['warn'], e)
        e = re.sub(r'(● in scope|●)', r'<span style="color:%s">\1</span>' % G['ok'], e)
        e = re.sub(r'(○ out of scope|○)', r'<span style="color:%s">\1</span>' % G['warn'], e)
        e = re.sub(r'(✗|×)', r'<span style="color:%s">\1</span>' % G['danger'], e)
        e = re.sub(r'(\[ [^\]]+ \])', r'<span style="color:%s">\1</span>' % G['accent'], e)
        e = re.sub(r'\b(POST|PUT|DELETE|PATCH)\b', r'<span style="color:%s;font-weight:700">\1</span>' % G['kw'], e)
        style = ''
        if n == 0 or n == len(lines) - 1:
            style = 'background:%s;display:inline-block;min-width:100%%' % G['surface']
        res.append('<span style="%s">%s</span>' % (style, e) if style else e)
    return '<pre class="term mock" style="color:%s;background:%s">%s</pre>' % (G['text'], G['bg'], '\n'.join(res))

red = open(RED, encoding='utf-8').read()
def blocks_after(marker, count=1, skip=0):
    i = red.index(marker)
    found = re.findall(r'```\n(.*?)\n```', red[i:], re.S)
    return found[skip:skip + count]

LOOKS = [('graphite', 'Graphite (default)', '{s}__120x40', False),
         ('light', 'Graphite light', '{s}-light__120x40', True),
         ('nightshade', 'Nightshade', '{s}-nightshade__120x40', False),
         ('hc', 'High contrast', '{s}-hc__120x40', False),
         ('hclight', 'High contrast light', '{s}-hc-light__120x40', True),
         ('c16', '16 colours, dark terminal', '{s}-c16__120x40', False),
         ('c16light', '16 colours, light terminal', '{s}-c16-light__120x40', True),
         ('none', 'No colour (NO_COLOR)', '{s}-none__120x40', False)]
VIEWS = [('traffic', 'Traffic list', 'traffic__populated'), ('space', 'Space menu', 'overlay__space-menu'),
         ('findings', 'Findings', 'findings__list'), ('map', 'Map', 'map__surface'),
         ('insertion', 'Insertion points', 'insertion__reveal'), ('quit', 'Quit dialog', 'dialog__quit')]

pal_html = []
for vid, vname, stem in VIEWS:
    for lid, lname, pat, light in LOOKS:
        s = pat.format(s=stem)
        pal_html.append('<div class="shot" data-view="%s" data-look="%s" hidden>%s</div>' % (vid, lid, cap(s, light)))

# Light accent candidates: the real graphite-light render (now built with the
# plum accent, #7d2a9a) with only the accent (= border_focus) recoloured.
ACCENTS = [('plum', 'Plum #7d2a9a (built default)', None, None),
           ('orange', 'Orange #b03a0a (before)', (176, 58, 10), None),
           ('berry', 'Berry #b01d63 (preset)', (176, 29, 99), None),
           ('indigo', 'Indigo #4b3cc4 (preset)', (75, 60, 196), None)]
acc_html = []
for vid, vname, stem in VIEWS:
    raw = open(os.path.join(CAP, stem + '-light__120x40.ansi'), encoding='utf-8').read()
    for aid, aname, rgb, crit in ACCENTS:
        t = raw
        if rgb:
            t = t.replace('2;125;42;154m', '2;%d;%d;%dm' % rgb).replace('2;125;42;154;', '2;%d;%d;%d;' % rgb)
        body, fg, bg = ansi_to_html(t, True)
        acc_html.append('<div class="shot" data-view="%s" data-acc="%s" hidden><pre class="term" style="color:%s;background:%s">%s</pre></div>'
                        % (vid, aid, fg, bg, body))
acc_btn = ''.join('<button type="button" class="chip" data-acc="%s">%s</button>' % (a, html.escape(n)) for a, n, _, _ in ACCENTS)
accview_btn = ''.join('<button type="button" class="chip" data-view="%s">%s</button>' % (v, html.escape(n)) for v, n, _ in VIEWS)

CHANGES = [
 ('colours', 'Your colours (built)', 'On first start HEXE now asks for a palette and an accent, re-theming the whole app live behind the card. Light palettes default to plum; presets Ember, Plum, Berry, Indigo, Teal, Moss, or your own hex, adjusted per palette until it is readable. Later: Settings › Display.', 'built · user decision 2026-11-28',
  None, [('cap:colours__graphite-light-plum__120x40', 1, 0), ('cap:colours__nightshade-berry__120x40', 1, 0), ('cap:colours__custom-accent__120x40', 1, 0), ('cap:colours__graphite-light-plum__80x24', 1, 0)]),
 ('eventlog', 'Event log (new)', 'Warnings and errors are only 8-second toasts today, and the Dashboard “Event log” is a static welcome page. Every warning and error is now kept, newest first, and Enter jumps to what it is about.', 'A-015 · A-617 · A-188',
  'dashboard__stub__120x40', [('4.10 Event log', 1, 0)]),
 ('traffic', 'Traffic list', 'The host crumb no longer reads like the proxy address, active filter chips never vanish on wide screens, sizes have units, state-changing methods stand out, a links column (F1) shows rows tied to findings, and the hint line leads with pivot and Recast.', 'A-001 · A-003 · A-156 · A-160 · A-201',
  'traffic__populated__120x40', [('**After, 120×40** (tier `two`', 1, 0), ('**After, 80×24** (tier `compact`', 1, 0), ('**Opened exchange, 80×24**', 1, 0)]),
 ('pivot', 'Context menu: numbered pivots and quick letters', 'The menu names its subject, pivots come first and are numbered so “.” then a digit is two keys, and every other row gets a highlighted quick letter like the Go menu (Send to Recast is always r). Opens with right-click, Shift+F10, the Menu key, Alt+M, “.” in lists, or after a Quick jump.', 'A-049 · A-052 · A-592 · A-598',
  'overlay__row-menu__120x40', [('#### Context menu (O-MENU) and pivot section', 1, 0)]),
 ('outbound', 'One outbound confirm', 'Single Cast, Cast group, Ritual, Quick Cast, scans, tool runs and the Apprentice all show target, scope verdict and volume before traffic leaves, with Cancel as the default.', 'A-250 · A-251 · A-254 · A-606 · A-610',
  None, [('#### Outbound confirm (new', 1, 0)]),
 ('go', 'Go menu (look kept)', 'The game-like look stays: one highlighted letter inside each name. Underneath, letters now agree with every other menu, the lens chip opens this menu, and the highlighted row explains itself in the status line.', 'A-030 · A-031 · A-033',
  'overlay__go-menu__120x40', [('### 4.5 Navigation menu', 1, 0)]),
 ('jump', 'Quick jump (new mode)', 'One key puts a short label on everything you can act on; typing the label jumps the cursor there. Then the context-menu key or Space acts on it, and those menus have letters too: jump, label, menu, letter. Jumping never fires anything.', 'new · P1 · P2',
  'traffic__populated__120x40', [('### 3.6 Quick jump', 1, 0)]),
 ('space', 'Space menu (verbs only)', 'The Space menu stops duplicating navigation and holds only actions on the selection; scan rows show the target and scope.', 'A-034 · A-035 · A-529',
  'overlay__space-menu__120x40', [('### 4.6 Space menu', 1, 0)]),
 ('held', 'Held (intercept)', 'Same grammar as Traffic: queue beside the message, how long each request has waited, one signal per fact, and turning intercept off with held requests asks first.', 'A-181 · A-184 · A-185 · A-186',
  'held__parked-response__120x40', [('### 4.4 Held', 2, 0)]),
 ('recast', 'Recast', 'The target and its scope verdict sit right after [ Cast ], the shown attempt is named on the response, drafts fork instead of being overwritten, and below 100 columns request and response stack.', 'A-250 · A-256 · A-257 · A-261 · A-267',
  'recast__response__120x40', [('### 4.15 Recast', 2, 0)]),
 ('ritual', 'Ritual', 'Target, scope and request count are on the bar on every view, Cancel never disappears at narrow widths, and progress is shown once.', 'A-252 · A-253 · A-279 · A-280',
  'ritual__results__120x40', [('### 4.18 Ritual', 2, 0)]),
 ('map', 'Map tree and card', 'Status is text instead of a colour-only bar, and the Next section with the pivots is pinned so it can never fall below the fold.', 'A-350 · A-355 · A-530',
  'map__surface__120x40', [('### 4.22 Map', 2, 0)]),
 ('findings', 'Findings', 'Status is always visible, the chip rows fold into the filter line, and an evidence row names its request (#11) so t opens it in Traffic.', 'A-378 · A-379 · A-380',
  'findings__detail-evidence__120x40', [('### 4.25 Findings', 1, 0)]),
 ('oracle', 'Signals › Oracle', 'Polling health stays on screen at every width, and a “Planted by” column links each callback to the request that carried the payload.', 'A-384 · A-385',
  'signals__oracle-interaction__120x40', [('### 4.26 Signals', 1, 0)]),
 ('scans', 'Jobs › scans', 'A Host column shows what each scan hit, ↻ means running only, and clearing finished scans is undoable.', 'A-367 · A-369 · A-371',
  'jobs__scans-tasks__120x40', [('### 4.27 Jobs', 1, 0)]),
 ('comparer', 'Comparer', 'One list with A/B marks and a diff whose sides stay aligned, with a + − ~ gutter that works without colour.', 'A-297 · A-300 · A-296',
  'comparer__two-items__120x40', [('### 4.20 Comparer', 1, 0)]),
 ('insertion', 'Insertion points', 'Candidates are readable (underlined text instead of a 1.45:1 colour), the point label is never cut, and Shift+click marks.', 'A-088 · A-089 · A-534',
  'insertion__reveal__120x40', [('### 4.14 Modes', 1, 0)]),
 ('apprentice', 'Apprentice window', 'Says only what is true about where data goes, offers Start once, and Tier 2 starts only through the outbound confirm.', 'A-077 · A-078 · A-079',
  'apprentice__window__120x40', [('### 4.12 Apprentice', 1, 0)]),
 ('tutorial', 'Tutorial step at 80×24', 'The unreadable one-line strip becomes a small box anchored away from the rows it describes, with the Next key named.', 'A-068 · A-069 · A-070',
  'tutorial__step-look__80x24', [('- **Tutorial step at 80×24', 1, 0)]),
 ('plugin', 'Plugin tab', 'HEXE draws all chrome; rows carry entities so pivots, t and Send to Recast work in plugin tabs like in built-in ones.', 'A-394 · A-396 · A-397 · A-640',
  None, [('### 5.4 Reference mockup', 2, 0)]),
]
ch_html = []
nav = []
for cid, title, why, ids, before, afters in CHANGES:
    nav.append('<a href="#c-%s">%s</a>' % (cid, html.escape(title)))
    mocks = []
    for marker, count, skip in afters:
        if marker.startswith('cap:'):
            stem = marker[4:]
            mocks.append(('real', cap(stem, 'light' in stem)))
            continue
        for b in blocks_after(marker, count, skip):
            mocks.append(('mock', colour_mock(b)))
    tabs = []
    panes = []
    if before:
        tabs.append('<button type="button" class="tab" data-pane="b">Before · real</button>')
        panes.append('<div class="pane" data-pane="b" hidden>%s</div>' % cap(before))
    for k, (kind, m) in enumerate(mocks):
        word = 'real' if kind == 'real' else 'mockup'
        label = 'After · %s' % word if len(mocks) == 1 else 'After · %s %d' % (word, k + 1)
        tabs.append('<button type="button" class="tab" data-pane="a%d">%s</button>' % (k, label))
        panes.append('<div class="pane" data-pane="a%d" hidden>%s</div>' % (k, m))
    ch_html.append('''<article class="change" id="c-%s"><header><h3>%s</h3><p>%s</p><p class="ids">Audit findings %s</p></header>
<div class="tabs" role="tablist">%s</div><div class="frame">%s</div></article>''' % (cid, html.escape(title), html.escape(why), html.escape(ids), ''.join(tabs), ''.join(panes)))

look_btn = ''.join('<button type="button" class="chip" data-look="%s">%s</button>' % (l, html.escape(n)) for l, n, _, _ in LOOKS)
view_btn = ''.join('<button type="button" class="chip" data-view="%s">%s</button>' % (v, html.escape(n)) for v, n, _ in VIEWS)

page = open(os.path.join(os.path.dirname(__file__), 'gallery_tpl.html'), encoding='utf-8').read()
page = page.replace('{{LOOKS}}', look_btn).replace('{{VIEWS}}', view_btn).replace('{{PALETTES}}', '\n'.join(pal_html))
page = page.replace('{{NAV}}', ' '.join(nav)).replace('{{CHANGES}}', '\n'.join(ch_html))
page = page.replace('{{ACCENTS}}', acc_btn).replace('{{ACCVIEWS}}', accview_btn).replace('{{ACCSHOTS}}', '\n'.join(acc_html))
open(OUT, 'w', encoding='utf-8').write(page)
print(len(page))
