# HEXE shell v2 ("lens shell"): build brief

You are in the HEXE repo. Read `CLAUDE.md`, `PROJECT_CHECKLIST.md` and the `hexe-tui-design` skill first, as `CLAUDE.md` says. Then read this whole brief before touching code.

## Why

I want a new shell for HEXE. The current one copies Burp's layout: 15 tool tabs in Burp's order, Intercept / HTTP history / WebSockets sub-tabs, a table over request | response, framed panes. That layout was made for a 1080p GUI and wastes the few cells a terminal has. `docs/hexe-spec.md` §1 already says HEXE must not be a Repeater/Intruder clone. The engine followed that (one store, lineage, the graph). The shell did not.

A design session produced the direction below, and I like the wide layout (mock 1): treat it as the target look. `docs/ux/design-audit-2026-11.md` concluded the look needs no rethink, but it measured against the existing skill. This brief overrides its verdict on layout. Its bug list (M1–M8) still stands.

Colour renderings of every mock below, next to captures of the current build, are at https://claude.ai/artifact/QMKU8ZgfrpwSL2HUk36172 (private to me; it is a reference for people, you do not need it).

## Decisions

Decided:
- The shell changes. The palette, theme tokens, the accent rule, the editor, the Action / keymap / hit-test architecture and every existing chord stay.
- Mock 1 is the target look.
- Recast keeps request left │ response right, as it is today. An opened exchange uses the same arrangement (mocks 5 and 6).

Open. These defaults apply unless I say otherwise in this session:
1. **Scope.** Build Phase U below: the new shell over today's tools. Do not start the tool merge ("Later") without asking me.
2. **Leader key.** `space` opens the Space menu in non-text contexts. Pick a chord for text-entry contexts per `docs/ux/keybindings.md` and tell me which.
3. **Names.** Traffic, Held, Map, Findings, Signals, Jobs and Bench are working titles. Use them, and keep each in one place so a rename is one edit.
4. **Default shell.** `[ui] shell = "classic"` stays the default until U7, which flips it to `"lens"`.
5. **Map.** The Map lens in §12 is a proposal I am still reviewing. Do U0 to U7 first, and ask me before starting U8 and U9.

## What was measured (main at 1486448, real app in tmux, 20 requests proxied to a local test server)

Do not re-derive these.

At 80×24, Proxy › HTTP history with request #11 selected:
- 9 of 24 rows are chrome: tab bar, sub-tab strip, pane border, filter bar, column header, border, border, border, status bar.
- 8 of 20 requests are visible.
- The URL column is 18 cells (`/search?q=hexe&so…`). Host takes 14 and holds the same value on every row.
- Request and response are two panes of 36 text cells and 7 rows. The request shows 6 of its 10 lines (User-Agent wraps), the response 7 of 8. Neither body is on screen.
- Recast at 80×24 is two 33-cell panes: User-Agent, Date and the JSON body wrap.

At 160×45 the URL column is still 18 cells while TLS and Comment are empty, Title is mostly empty, and Host and Tool repeat one value. Cause: `crates/hexe-tui/src/tools/proxy/columns.rs` gives `HistoryColumn::Url` a base width of 18 and hands leftover width to Host (≤24), Title (≤32) and Comment (≤24) before URL.

Code facts:
- Pane chrome is one function: `tools::pane_block(title, focused, theme)` in `crates/hexe-tui/src/tools/mod.rs`, called from 52 places in 22 files. Callers take `block.inner(rect)`, so changing the block changes every pane's inner area.
- `STACK_BELOW = 80`, `Split`, `PaneSet`, `PaneSpec` and `ToolId::ALL` (15 tools) live in the same file. The tab bar is `ui/tab_bar.rs`, the status bar `ui/status_bar.rs`.
- `AppState::chain()` in `app.rs` already swaps the key-context chain for overlays and for the modal insertion mode (`Context::Insertion`). The Space menu follows that pattern.
- `hexe_core::insertion::HeaderClass::{Standard, Custom}` exists. `render_view::graphics::Graphics { protocol, cell }` holds the cell size in pixels.
- There is no `[ui] density` or `[ui] shell` key yet (`crates/hexe-tui/assets/config.default.toml`).
- The audit's structural finding: every `Ctrl+Shift+letter` is spent, so rare actions have nowhere to land.

Targets for the new shell at 80×24 with the same data (mocks 3 and 4):

| | Today | Lens shell |
|---|---|---|
| Rows of chrome | 9 | 5 with the peek open, 3 closed |
| Requests on screen | 8 | 10 with the peek open, all 20 closed |
| Cells for the path | 18 | 38 (40 with the peek closed) |
| Selected request and response | heads only, bodies out of view | both whole messages (brief view) |

## The design

Four rules drive everything:
1. **Spend columns, not rows.** A terminal has about four times as many columns as rows. Every full-width bar costs 1/24 of an 80×24 screen.
2. **No frames.** A framed pane costs 2 rows and 4 columns (border plus padding).
3. **Fold what says nothing.** Constant columns and boilerplate headers.
4. **One thing at a time, fast.** Peek, open, back. An opened exchange gets the whole body, request left and response right.

### 1. Screen grid

```
row 0        context line, one per column, on `surface`
rows 1..h-2  body: columns separated by a single `│` in `border`
row h-1      status line on `surface`, full width
```

No tool tab bar, no sub-tab strip, no pane frames.

### 2. Width levels

| Body width | Columns | Mock |
|---|---|---|
| under 100 | one: the list, or the opened exchange after `Enter` (`Esc` returns). The peek splits it top and bottom. | 3, 4, 5 |
| 100 to 149 | two: list │ exchange | 2 |
| 150 and up | three: rail │ list │ exchange | 1, 6 |

Rail: 17 cells plus the separator. List: 62 cells in the three-column form, 48 % (at least 56) in the two-column form. The exchange takes the rest. Minimum size stays 60×16. Check 80×24, 120×40, 160×45 and 200×60. Column widths should be resizable through the same mechanism as split ratios (audit M9) if that work has landed.

Request and response, three cases:
- **Preview.** In the exchange column beside the list (mocks 1 and 2) the request sits above the response.
- **Opened exchange and Recast.** Request left │ response right, 50/50: the arrangement Recast has today, kept by my decision. `Enter` or `^R` opens it. The two panes then take the two widest columns: the whole body under 150 cells (mock 5); from 150 the list gives way and the rail stays (mock 6). Below 80 cells they stack, as today (`STACK_BELOW`).
- **Peek.** Its two briefs stack under 110 cells and sit side by side from 110.

### 3. Frameless panes and focus

- A pane is one header rule row plus content: `─ Title · meta ───── view switch ─`, rule in `border`, title in `text`, meta in `text_muted`. Content starts one cell in from the column edge.
- The focused pane draws its rule with `━` in `border_focus` and its title as `▸ Title` in bold accent (mock 5). That is today's thick-border vocabulary, so focus still survives 16 colours and `none`.
- The list has no rule; the context line is its header. Its focus cue is the accent `▸` on the selected row. Unfocused, the row keeps `selection` and the marker turns `text_muted`. Specify the `none`-mode cue in U0.
- Exactly one focus cue on screen. Overlays unfocus everything, as today.
- Controls that live in a top border today (deck titles, `Raw ─ Render`) stay in the rule. Editor status that lives in a bottom border today (`Ln 1, Col 1 · 0/275 B`, `read-only · JSON · ascii`) needs one new home for all editors, the rule's meta or the status line. Decide in U0.

### 4. Context line

Left to right:
1. the lens chip (` Traffic `, drawn like today's active tool tab), only when there is no rail;
2. the lens's view switcher. Today's sub-tabs become views of a lens: listed inline when they fit, otherwise the active one opens a menu. In the mocks the Traffic view is `all`;
3. crumbs: every folded constant column (`127.0.0.1:9000`);
4. the filter prompt `/ filter…`, or the active filter text;
5. right-aligned: quick-filter chips, then the count (`20`, with ` flows` added when there is room).

Give-way: the count never drops. A crumb or the filter prompt drops as a whole unit, never half a word. Everything on the line is a hit target and a palette action.

The exchange column's line reads `#id METHOD path` on the left and `status reason · size · time` on the right.

Recast's line reads origin or tab title, then `to <target>`, then the attempts strip on the right (mocks 5 and 6). It replaces today's tab strip and Target bar. The target never drops; the title truncates first. Clicking the target edits it, as `^L` does today.

### 5. Traffic list

- Columns: marker (2), `#`, Method (6), Path (flexible), Status (3), Size (5), then optional in this order: size bar (4), Type (4), Time (5). Optional columns are shed from the right as width shrinks.
- Path takes all leftover width and never drops below 32 cells while an optional column remains. This inverts the leftover rule in `columns.rs`.
- The query part of a path is `text_muted`.
- **Constant columns fold.** A column with one value across the whole filtered set is not drawn; the value shows as a crumb. This must be stable while scrolling: derive it from the active filter and from bounded, cached store facets computed off the UI thread, never from the visible rows and never by scanning in `render`.
- Title, TLS, UTC, Tool, Comment and the rest stay available through the existing column toggle.
- **Size bar:** 4 cells and 32 steps, `█` plus one of `▏▎▍▌▋▊▉`, linear in bytes against the largest value in the filtered set, at least one step. `text_disabled`, or `text_muted` on the selected row. Ritual results get the same bar for time (mock 8).
- **Minimap:** the last column, drawn only when the list is clipped. Each cell is `▀` with the foreground for its upper half and the background for its lower half, so one cell shows two slices of the list. A slice is `danger` if it holds a 5xx, `warn` for a 4xx, otherwise `text_muted` inside the viewport and `border` outside it.

### 6. Peek and the brief view

- `p` toggles a peek under the list: 10 rows at 80×24 (mock 4). From 110 cells its request and response sit side by side.
- The peek's rule reads `#11 POST /api/v1/cart ── 201 Created · 193 B · 0 ms   brief  raw`.
- **Brief view:** the start line, the headers that are not on the noise list, one line `+N name · name · …` naming the folded headers, then the body. It is a read-only display view. It never changes bytes and is never used for an editable buffer (architecture rule 2).
- The noise list is a config key with a default along the lines of Host, User-Agent, Accept*, Connection, Proxy-Connection, Content-Length, Date, Server, Sec-*. Validate, hot-reload and document it like every other key.
- Stacked request and response are separated by a dashed rule `┄` in `border`.
- View switches: request `brief  raw  hex`, response `raw  render` (plus `brief` in the peek). Brief is the default in the peek, raw in an opened exchange.

### 7. Space menu (mock 7)

- An overlay anchored above the status line on `surface`. Its top edge is `━` in `border_focus` with ` Space ` in bold accent. The screen underneath dims as under any overlay.
- Four groups: **Go** (lenses with live counts), **Act on <selection>** (the verbs valid for the selection; a disabled row shows its reason, as menus do), **Find**, **App**.
- One letter runs a row. Rows are hit targets. `Esc` closes.
- Every row is an `Action`. The letters live in a `[leader]` keymap context, so they are rebindable and listed in the palette and help.
- Bare `space` does not open it in text-entry contexts (editor, text input, palette).
- This is also the answer to the audit's structural finding: rare actions get a leader letter, not a new chord.

### 8. Rail and bench (mock 1)

- Row 0: `◆ project` on `surface`.
- Lenses with right-aligned counts (`0` in `text_disabled`). The active lens has the `selection` background, bold text and `▸`.
- `Bench` lists work in progress. Empty state: `nothing pinned`. State glyphs reuse `↻ ✗ •`.
- Bottom: proxy state (`● 127.0.0.1:8080`, `Intercept off` or `Intercept on · N`).
- Focusable and clickable. Tab order is rail, list, exchange. An action hides it.

### 9. Status line

- Left: where you are. `Traffic › 11/20` with a rail, `11/20 │ Intercept off` without. The intercept state and `N pending` never drop (existing rule).
- Right: hints in the existing style with the give-way rules of `shell.md` §4. The pinned last hint becomes `Space menu`. The palette keeps its chord.

### 10. Token map for the mocks

Text grids carry no colour. Use these existing tokens; no new colour is needed.

| Element | Token / style |
|---|---|
| context line, status line, Space menu background | `surface` |
| lens chip ` Traffic ` | `active_tab()` (`accent_fg` on `accent`, bold) |
| crumbs, labels | `text`; separators ` · ` and `│` in `border` |
| `/` of the filter prompt | `key`; placeholder `filter…` in `text_disabled` |
| chips, column headers, Type, Time, `#` ids | `text_muted` (selected row's id in `text`) |
| count | `text` bold |
| Method | `text` bold |
| Path | `text`; query part `text_muted` |
| Status | `http.status_1xx` … `http.status_5xx`, bold |
| bars | `text_disabled`; `text_muted` on the selected row |
| selected row | `selection` background, `▸` in `accent` |
| pane rule | `─` in `border`; focused `━` in `border_focus` with `▸ Title` in bold accent. Meta drops from the right when the rule is short (time, then size, then reason) |
| active item of a view switch (padded with a space each side in the grids) | `active_subtab()` |
| message text | the existing syntax tokens |
| brief fold line | `+N` in `text_muted` bold, names in `text_disabled` |
| line numbers | `text_disabled`; change mark `▎` in `warn` |
| rail: active lens | `selection` background, bold, `▸` in `accent` |
| rail: section label, `◆` | `text_muted`; empty state `text_disabled` |
| proxy dot `●` | `ok` |
| Recast target | `to` in `text_muted`, the URL in `text` |
| attempts strip | inactive attempts in `text_muted` with the status in its status colour; the active one as `active_subtab()` |
| hints | key in `key`, verb in `text`, ` · ` in `border` |
| status-line lens or tool name | bold accent, as today |
| Space menu | group titles `text_muted`, letters `key`, labels `text`, counts `text_muted` |
| Map: tree labels | `text`, hosts bold; detail `text_muted`; expand arrows `▼ ▶` and the scope dot `●` in `text_muted` |
| Map: unseen rows | `text_disabled` |
| Map: status bar `▄` | 2xx `border`, 3xx `info`, 4xx `warn`, 5xx `danger` |
| Map: severity badge | `theme.severity` (`HIGH` in `danger` bold, `MED ` in `warn` bold) |
| Map: card | section rules as pane rules; fact labels `text_muted`; param and cookie names in the `name` role, values in `string`; action keys in `key`; disabled actions `text_disabled` |

Every state keeps a non-colour cue. Check each new surface with `[ui] color = "none"` and in 16 colours.

### 11. Glyphs

New to the vocabulary: `┄` (dashed rule), `▀` (minimap), `▏▎▍▌▋▊▉█` (bars), `▄` (the Map's status bar). Register them in the glyph table. Each needs a plain fallback: bars as `#`, `┄` as `-`, the minimap hidden, the status bar as the worst class in text (`4xx`). No emoji and no Nerd Font icons.

### 12. The Map lens (proposal)

Target has five views today. Site map and Services are two separate trees over the same hosts, Graph is a third way through the same entities, and Scope and Credentials are lists. The Map is one tree and one card (mocks 9 to 12).

**The tree (view `surface`)**
- Hierarchy: host, then service (port and protocol), then path. An HTTP or HTTPS service carries the path tree that Site map shows per origin today. Other services are leaves.
- A chain of single-child folders collapses into one row (`/api/v1`).
- A row is a label followed by muted detail: the address; product and version; methods and `?param` names; `unseen · ffuf 403`. A collapsed host lists its open ports inline.
- Right columns: `Req` (requests in the subtree), `Status`, `Sev.`.
- `Status` is 6 cells of `▄`, one status class per cell, proportional to the subtree's requests, at least one cell for each class present. 2xx is `border`, 3xx `info`, 4xx `warn`, 5xx `danger`: neutral when fine, coloured when not.
- `Sev.` is the existing 4-cell severity badge. It shows on the node that owns the finding, and on an ancestor only while that ancestor is collapsed.
- The scope marker `●` shows on a host, and on a child only when its scope differs from its parent's. An out-of-scope host draws in `text_muted`.
- **Unseen:** an endpoint that a tool or a link discovered and that has no request yet draws in `text_disabled` with `unseen · <source> <status>`.
- A clipped tree gets the minimap. Its ticks mark nodes that own findings: `danger` for high, `warn` for medium.
- Today's keys stay: `a` include, `e` exclude, `u` undo, `r` run, `i` import, `/` filter, `.` pivot. New: `p` peek, and a key for "these requests in Traffic" (`t` in the mocks; choose it per `docs/ux/keybindings.md`).

**The card**
- The card is the graph view of the selected node. Its context line has the node's title on the left and `kind · where · scope` on the right. Below are sections, each a titled rule with a count. A section with nothing in it is not drawn.
- Sections by node kind. Host: Facts, Services, Findings, Credentials, Next, Imports. Service: facts and tool results, Findings, Credentials, Jobs, Next. Endpoint: Requests, Params, Cookies, Findings, Next.
- Sections come from the existing graph layer (`hexe_core::graph`): neighbours by `EdgeKind`, with the capped counts (`N+`), and `PivotGroup::{Send, Scan, Orchestrate}` as Next.
- Every row is a node or an action. `Enter` on a node re-centres the Map on it: the tree selection follows when the node is in the tree, otherwise the context line grows a breadcrumb trail, as the Graph view has today. `Enter` on an action runs it through the ordinary path with its scope confirm and argv review.
- Next lists the actions the existing `ActionRegistry` and availability probe offer for the node. An unavailable action is drawn disabled with its reason. An intrusive one keeps its `!`.
- With room, the lower part of the card previews the selected request in brief view (mock 9), so reading a request does not leave the Map. `Enter` on it opens the exchange, request │ response.
- Only the focused pane's selection carries the accent `▸`. The other pane's marker is `text_muted`.

**Views and widths**
- Views on the context line: `surface` (tree and card), `scope` (the rule list as it is today, frameless), `creds` (the credential list as it is today). Counts sit next to the names. Site map, Services and Graph stop being separate views.
- Width levels are the same as Traffic's: rail │ tree │ card from 150 cells, tree │ card from 100, and under 100 the tree alone with `p` for a peek of the card and `Enter` for the whole card.

**Cost rules**
- Subtree counts, status mixes and severity roll-ups come from bounded, cached aggregates computed off the UI thread over the F5 indexes (`entries_host_port`, `entries_host_method`, `findings_host`, `services_port`). Draw only the visible rows. Nothing is aggregated in `render`.

## Mock screens

These are exact cell grids: one glyph per cell. They show layout and copy. Colour is in the token map. Request #11 is selected in all of them.

### Mock 1: three columns, 160×45 (the target look)

```
 ◆ temporary     │ all · 127.0.0.1:9000   / filter…     static scope   20 flows │ #11 POST /api/v1/cart                              201 Created · 193 B · 0 ms
                 │    # Method Path                           Status  Size      │─ Request · 275 B ─────────────────────────────────────────── brief  raw  hex ─
▸ Traffic     20 │    1 GET    /                                 200   481 ▌    │ 1  POST /api/v1/cart HTTP/1.1
  Held         0 │    2 GET    /static/app.js                    200  3784 ████ │ 2  Host: 127.0.0.1:9000
  Map          1 │    3 GET    /static/site.css                  200  3770 ████ │ 3  User-Agent: Mozilla/5.0 (X11; Linux x86_64) Firefox/131.0
  Findings     0 │    4 POST   /login                            302   217 ▎    │ 4  Accept: */*
  Signals      0 │    5 GET    /account                          200   441 ▌    │ 5  Proxy-Connection: Keep-Alive
  Jobs         0 │    6 GET    /search?q=hexe&sort=name&page=1   200  2844 ███  │ 6  Cookie: sid=c0ffee1234
                 │    7 GET    /api/v1/users/42                  200   266 ▎    │ 7  Content-Type: application/json
                 │    8 GET    /api/v1/users/1                   403   219 ▎    │ 8  Content-Length: 45
  Bench          │    9 GET    /api/v1/users/9001                404   196 ▎    │ 9
  nothing pinned │   10 GET    /api/v1/orders                    200  2299 ██▍  │10  {"sku":"A-1001","qty":3,"coupon":"WELCOME10"}
                 │▸  11 POST   /api/v1/cart                      201   193 ▎    │
                 │   12 GET    /api/v1/export?fmt=csv&from=2026… 500   264 ▎    │
                 │   13 GET    /admin                            401   216 ▎    │
                 │   14 GET    /search?q=%3Cscript%3E&sort=price 200  2852 ███  │
                 │   15 PUT    /api/v1/users/42                  200   266 ▎    │
                 │   16 DELETE /api/v1/users/42                  200   266 ▎    │
                 │   17 GET    /favicon.ico                      404   182 ▎    │
                 │   18 GET    /api/v1/orders                    200  2299 ██▍  │
                 │   19 GET    /account                          200   441 ▌    │
                 │   20 GET    /search?q=shoes&sort=name&page=2  200  2844 ███  │
                 │                                                              │─ Response · 193 B ─────────────────────────────────────────────  raw  render ─
                 │                                                              │ 1  HTTP/1.1 201 Created
                 │                                                              │ 2  Server: BaseHTTP/0.6 Python/3.13.18
                 │                                                              │ 3  Date: Wed, 18 Nov 2026 13:46:10 GMT
                 │                                                              │ 4  Content-Type: application/json
                 │                                                              │ 5  Content-Length: 24
                 │                                                              │ 6  Server: shopd/2.4
                 │                                                              │ 7
                 │                                                              │ 8  {"ok": true, "items": 3}
                 │                                                              │
                 │                                                              │
                 │                                                              │
                 │                                                              │
                 │                                                              │
                 │                                                              │
                 │                                                              │
                 │                                                              │
                 │                                                              │
  Proxy          │                                                              │
  ● 127.0.0.1    │                                                              │
    :8080        │                                                              │
  Intercept off  │                                                              │
 Traffic › 11/20                                                               Enter open · ^R recast · ^I ritual · F9 points · . pivot · / filter · Space menu
```

### Mock 2: two columns, 120×40

```
 Traffic  all · 127.0.0.1:9000         static scope   20 │ #11 POST /api/v1/cart             201 Created · 193 B · 0 ms
    # Method Path                           Status  Size │─ Request · 275 B ────────────────────────── brief  raw  hex ─
    1 GET    /                                 200   481 │ 1  POST /api/v1/cart HTTP/1.1
    2 GET    /static/app.js                    200  3784 │ 2  Host: 127.0.0.1:9000
    3 GET    /static/site.css                  200  3770 │ 3  User-Agent: Mozilla/5.0 (X11; Linux x86_64) Firefox/131.0
    4 POST   /login                            302   217 │ 4  Accept: */*
    5 GET    /account                          200   441 │ 5  Proxy-Connection: Keep-Alive
    6 GET    /search?q=hexe&sort=name&page=1   200  2844 │ 6  Cookie: sid=c0ffee1234
    7 GET    /api/v1/users/42                  200   266 │ 7  Content-Type: application/json
    8 GET    /api/v1/users/1                   403   219 │ 8  Content-Length: 45
    9 GET    /api/v1/users/9001                404   196 │ 9
   10 GET    /api/v1/orders                    200  2299 │10  {"sku":"A-1001","qty":3,"coupon":"WELCOME10"}
▸  11 POST   /api/v1/cart                      201   193 │
   12 GET    /api/v1/export?fmt=csv&from=2026… 500   264 │
   13 GET    /admin                            401   216 │
   14 GET    /search?q=%3Cscript%3E&sort=price 200  2852 │
   15 PUT    /api/v1/users/42                  200   266 │
   16 DELETE /api/v1/users/42                  200   266 │
   17 GET    /favicon.ico                      404   182 │
   18 GET    /api/v1/orders                    200  2299 │
   19 GET    /account                          200   441 │─ Response · 193 B ────────────────────────────  raw  render ─
   20 GET    /search?q=shoes&sort=name&page=2  200  2844 │ 1  HTTP/1.1 201 Created
                                                         │ 2  Server: BaseHTTP/0.6 Python/3.13.18
                                                         │ 3  Date: Wed, 18 Nov 2026 13:46:10 GMT
                                                         │ 4  Content-Type: application/json
                                                         │ 5  Content-Length: 24
                                                         │ 6  Server: shopd/2.4
                                                         │ 7
                                                         │ 8  {"ok": true, "items": 3}
                                                         │
                                                         │
                                                         │
                                                         │
                                                         │
                                                         │
                                                         │
                                                         │
                                                         │
                                                         │
 11/20 │ Intercept off                 Enter open · ^R recast · ^I ritual · F9 points · . pivot · / filter · Space menu
```

### Mock 3: one column, 80×24, peek closed

```
 Traffic  all · 127.0.0.1:9000   / filter…   2xx 3xx 4xx 5xx  static scope   20
    # Method Path                                  Status  Size      Type  Time
    1 GET    /                                        200   481 ▌    html  2 ms
    2 GET    /static/app.js                           200  3784 ████ js    1 ms
    3 GET    /static/site.css                         200  3770 ████ css   0 ms
    4 POST   /login                                   302   217 ▎    -     0 ms
    5 GET    /account                                 200   441 ▌    html  0 ms
    6 GET    /search?q=hexe&sort=name&page=1          200  2844 ███  html  0 ms
    7 GET    /api/v1/users/42                         200   266 ▎    json  0 ms
    8 GET    /api/v1/users/1                          403   219 ▎    json  0 ms
    9 GET    /api/v1/users/9001                       404   196 ▎    json  0 ms
   10 GET    /api/v1/orders                           200  2299 ██▍  json  0 ms
▸  11 POST   /api/v1/cart                             201   193 ▎    json  0 ms
   12 GET    /api/v1/export?fmt=csv&from=2026-01-01   500   264 ▎    text  0 ms
   13 GET    /admin                                   401   216 ▎    html  0 ms
   14 GET    /search?q=%3Cscript%3E&sort=price        200  2852 ███  html  0 ms
   15 PUT    /api/v1/users/42                         200   266 ▎    json  0 ms
   16 DELETE /api/v1/users/42                         200   266 ▎    json  0 ms
   17 GET    /favicon.ico                             404   182 ▎    html  0 ms
   18 GET    /api/v1/orders                           200  2299 ██▍  json  0 ms
   19 GET    /account                                 200   441 ▌    html  0 ms
   20 GET    /search?q=shoes&sort=name&page=2         200  2844 ███  html  0 ms

 11/20 │ Intercept off             Enter open · p peek · ^R recast · Space menu
```

### Mock 4: one column, 80×24, peek open with the brief view

```
 Traffic  all · 127.0.0.1:9000   / filter…   2xx 3xx 4xx 5xx  static scope   20
    # Method Path                                Status  Size      Type  Time
    6 GET    /search?q=hexe&sort=name&page=1        200  2844 ███  html  0 ms  ▀
    7 GET    /api/v1/users/42                       200   266 ▎    json  0 ms  ▀
    8 GET    /api/v1/users/1                        403   219 ▎    json  0 ms  ▀
    9 GET    /api/v1/users/9001                     404   196 ▎    json  0 ms  ▀
   10 GET    /api/v1/orders                         200  2299 ██▍  json  0 ms  ▀
▸  11 POST   /api/v1/cart                           201   193 ▎    json  0 ms  ▀
   12 GET    /api/v1/export?fmt=csv&from=2026-01-01 500   264 ▎    text  0 ms  ▀
   13 GET    /admin                                 401   216 ▎    html  0 ms  ▀
   14 GET    /search?q=%3Cscript%3E&sort=price      200  2852 ███  html  0 ms  ▀
   15 PUT    /api/v1/users/42                       200   266 ▎    json  0 ms  ▀
─ #11 POST /api/v1/cart ────────────── 201 Created · 193 B · 0 ms   brief  raw ─
 POST /api/v1/cart HTTP/1.1
 Cookie: sid=c0ffee1234
 Content-Type: application/json
 +5 Host · User-Agent · Accept · Proxy-Connection · Content-Length
 {"sku":"A-1001","qty":3,"coupon":"WELCOME10"}
 ┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄
 HTTP/1.1 201 Created
 Content-Type: application/json
 +4 Server · Date · Content-Length · Server
 {"ok": true, "items": 3}
 11/20 │ Intercept off       Enter open · p close peek · ^R recast · Space menu
```

### Mock 5: Recast, 80×24: request left │ response right

The arrangement is today's Recast without the frames: 36 and 35 text cells and 21 rows, where today has 33 and 18. It applies from U1. The request pane is focused (`━`). The context line carries the origin, the target and the attempts strip, third attempt active. The attempts strip, the ` Traffic ` chip and the change marks on lines 8 and 10 belong to the later merge; in Phase U the same line carries today's Recast data (the chip reads ` Recast `, then the tab switcher, the target and the history position). Attempt 3 and its response are illustrative data.

```
 Traffic  #11 POST /api/v1/cart to http://127.0.0.1:9000  1 201  2 400   3 201
━ ▸ Request · 276 B ━━ brief  raw  hex ━│─ Response · 201 · 194 B  raw  render ─
 1  POST /api/v1/cart HTTP/1.1          │ 1  HTTP/1.1 201 Created
 2  Host: 127.0.0.1:9000                │ 2  Server: BaseHTTP/0.6 Python/3.13.18
 3  User-Agent: Mozilla/5.0 (X11; Linux │ 3  Date: Wed, 18 Nov 2026 13:52:07 GMT
    x86_64) Firefox/131.0               │ 4  Content-Type: application/json
 4  Accept: */*                         │ 5  Content-Length: 25
 5  Proxy-Connection: Keep-Alive        │ 6  Server: shopd/2.4
 6  Cookie: sid=c0ffee1234              │ 7
 7  Content-Type: application/json      │ 8  {"ok": true, "items": -3}
 8▎ Content-Length: 46                  │
 9                                      │
10▎ {"sku":"A-1001","qty":-3,"coupon":"W│
    ELCOME10"}                          │
                                        │
                                        │
                                        │
                                        │
                                        │
                                        │
                                        │
                                        │
                                        │
 Recast │ Intercept off        ^Space cast · F9 points · ^I ritual · Space menu
```

### Mock 6: Recast, 160×45: the list gives way, the rail stays

The bench item is the active row of the rail. Traffic counts 23 because the three casts are rows in the one store.

```
 ◆ temporary     │ #11 POST /api/v1/cart to http://127.0.0.1:9000                                                                attempts 1 201  2 400   3 201
                 │━ ▸ Request · 276 B ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━ brief  raw  hex ━│─ Response · 201 Created · 194 B · 2 ms ───────────────  raw  render ─
  Traffic     23 │ 1  POST /api/v1/cart HTTP/1.1                                         │ 1  HTTP/1.1 201 Created
  Held         0 │ 2  Host: 127.0.0.1:9000                                               │ 2  Server: BaseHTTP/0.6 Python/3.13.18
  Map          1 │ 3  User-Agent: Mozilla/5.0 (X11; Linux x86_64) Firefox/131.0          │ 3  Date: Wed, 18 Nov 2026 13:52:07 GMT
  Findings     0 │ 4  Accept: */*                                                        │ 4  Content-Type: application/json
  Signals      0 │ 5  Proxy-Connection: Keep-Alive                                       │ 5  Content-Length: 25
  Jobs         0 │ 6  Cookie: sid=c0ffee1234                                             │ 6  Server: shopd/2.4
                 │ 7  Content-Type: application/json                                     │ 7
                 │ 8▎ Content-Length: 46                                                 │ 8  {"ok": true, "items": -3}
  Bench          │ 9                                                                     │
▸ /api/v1/cart 3 │10▎ {"sku":"A-1001","qty":-3,"coupon":"WELCOME10"}                     │
                 │                                                                       │
                 │                                                                       │
                 │                                                                       │
                 │                                                                       │
                 │                                                                       │
                 │                                                                       │
                 │                                                                       │
                 │                                                                       │
                 │                                                                       │
                 │                                                                       │
                 │                                                                       │
                 │                                                                       │
                 │                                                                       │
                 │                                                                       │
                 │                                                                       │
                 │                                                                       │
                 │                                                                       │
                 │                                                                       │
                 │                                                                       │
                 │                                                                       │
                 │                                                                       │
                 │                                                                       │
                 │                                                                       │
                 │                                                                       │
                 │                                                                       │
                 │                                                                       │
                 │                                                                       │
                 │                                                                       │
  Proxy          │                                                                       │
  ● 127.0.0.1    │                                                                       │
    :8080        │                                                                       │
  Intercept off  │                                                                       │
 Recast › attempt 3 of 3                                                                            ^Space cast · F9 points · ^I ritual · Esc back · Space menu
```

### Mock 7: the Space menu, 80×24

The list underneath is dimmed.

```
 Traffic  all · 127.0.0.1:9000   / filter…   2xx 3xx 4xx 5xx  static scope   20
    # Method Path                                  Status  Size      Type  Time
    1 GET    /                                        200   481 ▌    html  2 ms
    2 GET    /static/app.js                           200  3784 ████ js    1 ms
    3 GET    /static/site.css                         200  3770 ████ css   0 ms
    4 POST   /login                                   302   217 ▎    -     0 ms
    5 GET    /account                                 200   441 ▌    html  0 ms
    6 GET    /search?q=hexe&sort=name&page=1          200  2844 ███  html  0 ms
    7 GET    /api/v1/users/42                         200   266 ▎    json  0 ms
    8 GET    /api/v1/users/1                          403   219 ▎    json  0 ms
    9 GET    /api/v1/users/9001                       404   196 ▎    json  0 ms
   10 GET    /api/v1/orders                           200  2299 ██▍  json  0 ms
▸  11 POST   /api/v1/cart                             201   193 ▎    json  0 ms
   12 GET    /api/v1/export?fmt=csv&from=2026-01-01   500   264 ▎    text  0 ms
   13 GET    /admin                                   401   216 ▎    html  0 ms
━ Space ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
  Go                 Act on #11           Find                 App
  t Traffic     20   r recast             / filter             b bench      0
  h Held         0   i ritual             ; search bodies      , settings
  m Map          1   s scan points…       . pivot              ? keys
  f Findings     0   d compare with…      g go to id…          q quit
  o Signals      0   x transmute…
  j Jobs         0   y copy as…
 Space │ Intercept off                                   letter run · Esc close
```

### Mock 8: Ritual results as the Traffic list filtered to one run, 80×24

Target for the later merge. Row 5 is selected. The header shows progress (`███▍` on a `border` track) and `20/48`. Run data is illustrative.

```
 Traffic  ritual #1 · POST /api/v1/cart · qty                   ███▍      20/48
    # Payload                                    Status  Size         Time
    0 3  baseline                                   201   193 ▋       2 ms ▏
    1 0                                             400   231 ▊       2 ms ▏
    2 -1                                            201   194 ▋       2 ms ▏
    3 -3                                            201   194 ▋       3 ms ▏
    4 2147483648                                    201   201 ▋       2 ms ▏
▸   5 99999999999999999999                          500  1284 ████  412 ms ████
    6 1e309                                         500  1291 ████  380 ms ███▊
    7 3.0000001                                     400   231 ▊       2 ms ▏
    8 null                                          400   229 ▊       2 ms ▏
    9 true                                          201   193 ▋       2 ms ▏
   10 "3"                                           201   193 ▋       2 ms ▏
   11 []                                            400   229 ▊       3 ms ▏
   12 {}                                            400   229 ▊       2 ms ▏
   13 3·                                            201   193 ▋       2 ms ▏
   14 0x10                                          400   233 ▊       2 ms ▏
   15 NaN                                           400   228 ▊       2 ms ▏
   16 -0                                            400   231 ▊       2 ms ▏
   17 3;                                            400   231 ▊       3 ms ▏
   18 03                                            201   193 ▋       2 ms ▏
   19 3e0                                           201   193 ▋       2 ms ▏

 Ritual #1 │ running      Enter open · s sort · p peek · ^R recast · Space menu
```

### Mock 9: the Map, three columns, 160×45, an endpoint selected

Map mocks use illustrative engagement data. The paths under `shop.acme.test` are the session of the other mocks plus the three recast attempts. The tree has focus; `cart` is selected. In the card, request #23 is selected with a muted marker and previewed below in brief view.

The grids cannot show which cells of a status bar are coloured. Status mixes behind the bars, as 2xx/3xx/4xx/5xx: `shop.acme.test` and `443 https` 16/1/5/1; `/api/v1` 8/0/3/1; `cart` 3/0/1/0; `export` 0/0/0/1; `users` 3/0/2/0; `users/1`, `users/9001`, `/admin` and `/favicon.ico` 0/0/1/0; `/login` 0/1/0/0; every other row is all 2xx.

```
 ◆ acme          │ surface  scope 2  creds 1   / filter…     in scope   3 hosts │ /api/v1/cart                         endpoint · shop.acme.test:443 · in scope
                 │   Host, service, path                        Req Status Sev. │─ Requests 4 ──────────────────────────────────────────────────────────────────
  Traffic     35 │ ● ▼ shop.acme.test  192.0.2.10                23 ▄▄▄▄▄▄      │  #11  POST  201   193 B  proxy
  Held         0 │       22 ssh  OpenSSH 9.7p1                                  │  #21  POST  201   193 B  recast
▸ Map          3 │       80 http  nginx · redirects to 443                      │  #22  POST  400   231 B  recast  qty 0
  Findings     4 │     ▼ 443 https  nginx 1.24.0                 23 ▄▄▄▄▄▄      │▸ #23  POST  201   194 B  recast  qty -3
  Signals      0 │         /  GET                                 1 ▄▄▄▄▄▄      │─ Params 3 ────────────────────────────────────────────────────────────────────
  Jobs         4 │         /account  GET                          2 ▄▄▄▄▄▄      │  body.json.value  sku     A-1001
                 │         /admin  GET                            1 ▄▄▄▄▄▄      │  body.json.value  qty     3 values: 3 · 0 · -3
                 │       ▼ /api/v1                               12 ▄▄▄▄▄▄      │  body.json.value  coupon  WELCOME10
  Bench          │▸          cart  POST                           4 ▄▄▄▄▄▄ HIGH │─ Cookies 1 ───────────────────────────────────────────────────────────────────
  /api/v1/cart 3 │           debug  unseen · ffuf 403                           │  sid  c0ffee1234  in 17 requests on this host
                 │           export  GET  ?fmt ?from              1 ▄▄▄▄▄▄ MED  │─ Findings 1 ──────────────────────────────────────────────────────────────────
                 │           orders  GET                          2 ▄▄▄▄▄▄      │  HIGH  Order quantity accepts negative values  evidence #23
                 │         ▼ users                                5 ▄▄▄▄▄▄      │─ Next ────────────────────────────────────────────────────────────────────────
                 │             1  GET                             1 ▄▄▄▄▄▄      │  F9  scan points on #23  7 checks match body.json.value
                 │             42  GET PUT DELETE                 3 ▄▄▄▄▄▄      │  ^R  recast #23
                 │             9001  GET                          1 ▄▄▄▄▄▄      │  ^I  ritual on qty
                 │         /backup  unseen · ffuf 200                           │  t   these 4 requests in Traffic
                 │         /favicon.ico  GET                      1 ▄▄▄▄▄▄      │─ #23 POST /api/v1/cart ──────────────────── 201 Created · 194 B   brief  raw ─
                 │         /login  POST                           1 ▄▄▄▄▄▄      │ POST /api/v1/cart HTTP/1.1
                 │         /search  GET  ?q ?sort ?page           3 ▄▄▄▄▄▄      │ Cookie: sid=c0ffee1234
                 │         /static  2 files                       2 ▄▄▄▄▄▄      │ Content-Type: application/json
                 │       8080 http  Jetty 11 · not browsed                      │ +4 Host · User-Agent · Accept · Content-Length
                 │ ● ▼ fs01.corp.acme.test  192.0.2.20                          │ {"sku":"A-1001","qty":-3,"coupon":"WELCOME10"}
                 │       445 smb  Windows Server 2016 · signin…            HIGH │ ┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄
                 │       3389 rdp                                               │ HTTP/1.1 201 Created
                 │       5985 winrm                                             │ Content-Type: application/json
                 │   ▶ cdn.acme.test  443 https                  12 ▄▄▄▄▄▄      │ +3 Server · Date · Content-Length
                 │                                                              │ {"ok": true, "items": -3}
                 │                                                              │
                 │                                                              │
                 │                                                              │
                 │                                                              │
                 │                                                              │
                 │                                                              │
                 │                                                              │
                 │                                                              │
                 │                                                              │
                 │                                                              │
  Proxy          │                                                              │
  ● 127.0.0.1    │                                                              │
    :8080        │                                                              │
  Intercept off  │                                                              │
 Map › shop.acme.test:443/api/v1/cart                                  Enter open · a include · e exclude · r run · t traffic · . pivot · / filter · Space menu
```

### Mock 10: the Map, two columns, 120×40, a host selected

```
 Map   surface  scope 2  creds 1      in scope   3 hosts │ shop.acme.test                               host · in scope
   Host, service, path                   Req Status Sev. │─ Facts ──────────────────────────────────────────────────────
▸● ▼ shop.acme.test  192.0.2.10           23 ▄▄▄▄▄▄      │  Address  192.0.2.10
       22 ssh  OpenSSH 9.7p1                             │  Names    shop.acme.test certificate · www.acme.test PTR
       80 http  nginx · redirects to 443                 │  OS       Linux 5.0 - 6.2  nmap guess
     ▼ 443 https  nginx 1.24.0            23 ▄▄▄▄▄▄      │  Seen     Nov 17 10:02 to Nov 18 13:52
         /  GET                            1 ▄▄▄▄▄▄      │  Scope    in scope  rule *.acme.test
         /account  GET                     2 ▄▄▄▄▄▄      │─ Services 4 ─────────────────────────────────────────────────
         /admin  GET                       1 ▄▄▄▄▄▄      │  22    ssh    OpenSSH 9.7p1
       ▼ /api/v1                          12 ▄▄▄▄▄▄      │  80    http   nginx · redirects to 443
           cart  POST                      4 ▄▄▄▄▄▄ HIGH │  443   https  nginx 1.24.0 · 23 requests  HIGH
           debug  unseen · ffuf 403                      │  8080  http   Jetty 11 · not browsed
           export  GET  ?fmt ?from         1 ▄▄▄▄▄▄ MED  │─ Findings 2 ─────────────────────────────────────────────────
           orders  GET                     2 ▄▄▄▄▄▄      │  HIGH  Order quantity accepts negative values
         ▼ users                           5 ▄▄▄▄▄▄      │  MED   Stack trace in error response
             1  GET                        1 ▄▄▄▄▄▄      │─ Credentials 1 ──────────────────────────────────────────────
             42  GET PUT DELETE            3 ▄▄▄▄▄▄      │  shop admin  Password  admin@acme.test
             9001  GET                     1 ▄▄▄▄▄▄      │─ Next ───────────────────────────────────────────────────────
         /backup  unseen · ffuf 200                      │  r   nmap: service scan
         /favicon.ico  GET                 1 ▄▄▄▄▄▄      │      ffuf: common paths  on 8080
         /login  POST                      1 ▄▄▄▄▄▄      │      sslscan: protocols, ciphers, certificate  on 443
         /search  GET  ?q ?sort ?page      3 ▄▄▄▄▄▄      │      nxc: spray  no matching service
         /static  2 files                  2 ▄▄▄▄▄▄      │─ Imports 2 ──────────────────────────────────────────────────
       8080 http  Jetty 11 · not browsed                 │  scan2.xml  Nov 18 09:10 · 1 new service
 ● ▼ fs01.corp.acme.test  192.0.2.20                     │  scan1.xml  Nov 17 10:00 · 3 hosts · 9 services
       445 smb  Windows Server 2016 · s…            HIGH │
       3389 rdp                                          │
       5985 winrm                                        │
   ▶ cdn.acme.test  443 https             12 ▄▄▄▄▄▄      │
                                                         │
                                                         │
                                                         │
                                                         │
                                                         │
                                                         │
                                                         │
                                                         │
                                                         │
                                                         │
 shop.acme.test │ Intercept off           Enter open · a include · e exclude · r run · t traffic · . pivot · Space menu
```

### Mock 11: the Map, one column, 80×24

```
 Map   surface  scope 2  creds 1   / filter…       in scope  hide:404   3 hosts
   Host, service, path                                        Req Status Sev.
 ● ▼ shop.acme.test  192.0.2.10                                23 ▄▄▄▄▄▄       ▀
       22 ssh  OpenSSH 9.7p1                                                   ▀
       80 http  nginx · redirects to 443                                       ▀
     ▼ 443 https  nginx 1.24.0                                 23 ▄▄▄▄▄▄       ▀
         /  GET                                                 1 ▄▄▄▄▄▄       ▀
         /account  GET                                          2 ▄▄▄▄▄▄       ▀
         /admin  GET                                            1 ▄▄▄▄▄▄       ▀
       ▼ /api/v1                                               12 ▄▄▄▄▄▄       ▀
▸          cart  POST                                           4 ▄▄▄▄▄▄ HIGH  ▀
           debug  unseen · ffuf 403                                            ▀
           export  GET  ?fmt ?from                              1 ▄▄▄▄▄▄ MED   ▀
           orders  GET                                          2 ▄▄▄▄▄▄       ▀
         ▼ users                                                5 ▄▄▄▄▄▄       ▀
             1  GET                                             1 ▄▄▄▄▄▄       ▀
             42  GET PUT DELETE                                 3 ▄▄▄▄▄▄       ▀
             9001  GET                                          1 ▄▄▄▄▄▄       ▀
         /backup  unseen · ffuf 200                                            ▀
         /favicon.ico  GET                                      1 ▄▄▄▄▄▄       ▀
         /login  POST                                           1 ▄▄▄▄▄▄       ▀
         /search  GET  ?q ?sort ?page                           3 ▄▄▄▄▄▄       ▀
         /static  2 files                                       2 ▄▄▄▄▄▄       ▀
 cart │ Intercept off      Enter open · p peek · a include · r run · Space menu
```

### Mock 12: the Map, 80×24, peek on a service

The tree is scrolled; `445 smb` is selected.

```
 Map   surface  scope 2  creds 1   / filter…       in scope  hide:404   3 hosts
   Host, service, path                                        Req Status Sev.
             9001  GET                                          1 ▄▄▄▄▄▄       ▀
         /backup  unseen · ffuf 200                                            ▀
         /favicon.ico  GET                                      1 ▄▄▄▄▄▄       ▀
         /login  POST                                           1 ▄▄▄▄▄▄       ▀
         /search  GET  ?q ?sort ?page                           3 ▄▄▄▄▄▄       ▀
         /static  2 files                                       2 ▄▄▄▄▄▄       ▀
       8080 http  Jetty 11 · not browsed                                       ▀
 ● ▼ fs01.corp.acme.test  192.0.2.20                                           ▀
▸      445 smb  Windows Server 2016 · signing off                        HIGH  ▀
       3389 rdp                                                                ▀
       5985 winrm                                                              ▀
   ▶ cdn.acme.test  443 https                                  12 ▄▄▄▄▄▄       ▀
─ 445 smb on fs01.corp.acme.test ────────────────────────── service · in scope ─
  Product   Windows Server 2016 Standard 14393  FS01 · corp.acme.test
  SMB       signing not required · SMBv1 enabled
  Findings  HIGH  SMB signing not required
  Creds     lab admin  CORP\admin · valid · 2 shares readable
  Jobs      #9 nxc: smb enumeration  Nov 17 10:30 · done
  Seen      Nov 17 10:00 to Nov 18 09:10  2 imports
  Next      r nxc: list shares · nxc: spray ! intrusive
              nmap: smb scripts · create finding…
 445 smb │ Intercept off         Enter open · p close peek · r run · Space menu
```

## Where the fifteen tabs go

Phase U maps lenses onto today's tool views. Nothing is merged yet, and every `ToolId` stays reachable.

| Lens or place | Phase U: opens today's | Later: the merge |
|---|---|---|
| Traffic | views `proxy` (Proxy › HTTP history), `all` (Logger), `sockets` (Proxy › WebSockets history) | one list over the one store; the source is a filter |
| Held | Proxy › Intercept; the count is the pending queue | a held request opens like any exchange, with forward and drop |
| Map | Target: Site map, Services, Scope, Credentials, Graph | one tree and one card (§12, mocks 9 to 12): Site map, Services and Graph merge; Scope and Credentials stay as views |
| Findings | Findings | unchanged |
| Signals | Oracle, Canary | unchanged |
| Jobs | Tools | running jobs also on the bench |
| Bench | Recast tabs, Ritual attacks, Scanner tasks; an item opens that tool on that tab | recast in place, still request │ response, with attempts hanging off the original (mocks 5 and 6); Ritual and scan results as Traffic filtered to the run (mock 8) |
| Space menu: App, Act | Transmuter, Comparer, Dashboard (event log), Extensions, Settings | Transmuter and Comparer become sheets on a selection |

## DPI: what is and is not possible

A program cannot change the size of a cell: the terminal owns the font and no portable escape code sets it. Four things change how much fits, largest first. Only the second is in Phase U.

1. **A finer grid.** A font at 80 % with rows at 90 % turns the same window from 80×24 into 100×33, about 70 % more cells. HEXE can ship terminal profiles and a launcher that opens it in its own window. Key names checked against upstream sources on 2026-11-18: kitty `font_size`, `modify_font cell_height`; Alacritty `[font] size`, `[font] offset = { x, y }`; WezTerm `font_size`, `line_height`; Ghostty `font-size`, `adjust-cell-height`. foot was not checked. HEXE already knows the cell size in pixels, so it can suggest a smaller font when cells are large.
2. **A denser layout.** This brief. Add `[ui] density` only if a roomier variant turns out to be wanted.
3. **Marks smaller than a cell**, for anything that is not text: eighth blocks (8 steps per cell one way), half blocks (2 rows per cell), braille (2×4 dots). The bars and the minimap above use them.
4. **Real text sizes in kitty** (text-sizing protocol, kitty 0.40+), facts from kitty's own spec:
   - The escape is `ESC ] 66 ; metadata ; text` ended by `BEL` or `ESC \`, with at most 4096 bytes of text. Metadata is colon-separated `key=value`.
   - `s` 1–7 is the scale: a glyph owns an `s × s` block of cells. `w` 0–7 is the width in cells. `n` and `d` (0–15, `d > n`) are a fractional scale inside the block. `v` and `h` (0–2) align it.
   - Two half-size characters in one cell: send `n=1:d=2:w=1` once per pair of characters.
   - It cannot add rows.
   - Detect it with cursor-position reports: send `CR`, CPR, `ESC]66;w=2; BEL`, CPR, `ESC]66;s=2; BEL`, CPR and compare the three positions.
   - Support outside kitty is partial or missing (a tracker lists foot as supporting it and Ghostty as parsing without drawing; neither verified). ratatui has no support for it; it would need a post-draw layer like `render_view::image::layer::ImageLayer`.
   - Treat it as an optional experiment after everything else.

Do not build on terminal-specific ways of changing the font size at runtime.

## Phase U: the new shell over today's tools

Add this phase to `PROJECT_CHECKLIST.md` (no `U` ids exist yet) and work it item by item with the definition of done in `CLAUDE.md`.

- **U0 Spec.** The ux-engineer rewrites `docs/ux/shell.md` for the lens shell: grid, width levels, context line and its give-way rules, frameless panes, focus cues in truecolor, 16 colours and `none`, rail, Space menu, status line. Update the state table in `docs/ux/theme.md`, the glyph table, and §4–§5 of `.claude/skills/hexe-tui-design/SKILL.md`. Append the decision to `CLAUDE.md`. Settle the open points named above: where editor status goes, the list's `none`-mode focus cue, the chord for the Space menu in text-entry contexts. No code.
- **U1 Shell switch and frameless panes.** `[ui] shell = "classic" | "lens"`: documented, validated, hot-reloaded, editable in Settings. Recast keeps its 50/50 request │ response split and stacks below 80 cells, as today. Under `lens`, pane chrome is the header rule only: change `pane_block` (callers use `block.inner(rect)`, so inner areas follow), and add the column separators and the heavy-rule focus cue. The classic shell must render exactly as before; its snapshots do not change.
- **U2 Context line.** It replaces the tab bar, sub-tab strips, the filter-bar row and the list's pane title: lens chip, view switcher, crumbs, filter prompt, chips, count, give-way rules, hit targets.
- **U3 Traffic list.** Path-first widths, muted query, constant-column folding, size bar, minimap. Applies to the Proxy history and Logger tables, which share `columns.rs`.
- **U4 Peek and brief view.**
- **U5 Width levels and the rail.** One, two and three columns, the `Enter` / `Esc` ladder (an opened exchange is request │ response, and from 150 cells the list gives way while the rail stays), the rail with the Phase U lens mapping and the bench.
- **U6 Space menu.**
- **U7 Flip the default.** `lens` becomes the default. Re-record snapshots, update `docs/KEYBINDINGS.md`, `docs/CONFIG.md` and the wiki, and have qa-tester run a full pass at 60×16, 80×24, 120×40, 160×45 and 200×60 by keyboard and mouse.

Acceptance for U1–U5, checked in the real app (`tmux capture-pane -p -e -N`) with 20 history rows and a 10-line JSON request selected: the 80×24 targets in the table above hold, at 160×45 the path column is at least 32 cells and no drawn column repeats one value, and Recast at 80×24 shows request and response side by side with at least 36 and 35 text cells over 21 rows.

After U7, and only once I have confirmed the Map proposal (decision 5):
- **U8 Map: the surface tree.** The unified host, service and path tree of §12 with its `Req`, `Status` and `Sev.` columns, compact folders, inherited scope markers, unseen rows and the minimap. It replaces the Site map and Services views under the lens shell.
- **U9 Map: the node card.** Sections from the graph layer, Next from the action registry, drill-in with back and a breadcrumb, the request preview, the peek. It replaces the Graph view and Site map's Contents, Request and Response panes.

Later, only after I say go:
- **The merge:** Traffic over the one store, recast in place with attempts and change marks (mocks 5 and 6), Ritual and scan results as filtered Traffic (mock 8), the bench as the store's work list.
- **Extras:** terminal profiles and launcher, sub-cell graphs elsewhere, the kitty text-size experiment, a pixel timeline through the existing image encoders.

## Rules of engagement

- `CLAUDE.md` governs: the architecture rules, the coding conventions, the agents and the definition of done, Conventional Commits with the item id (`feat(shell): … [U1]`), the progress log.
- For the lens shell this brief supersedes `docs/ux/shell.md` §1–§2 and the skill's §4 (borders) and §5 (layout rows). Fix those documents in U0. Do not work around them.
- Keep: semantic tokens only, accent as a pointer, raw bytes authoritative, mouse parity with recorded hit regions, every action in the palette, `color = "none"` legibility, hot-reloaded config, the 60×16 minimum, the performance budgets in the skill's §6. No work in `render`.
- Do not remove the classic shell before U7. Do not rename tools, config keys or keymap contexts in this phase. Do not change `hexe-core` beyond small pure helpers.
- The audit's M1–M8 are separate bug fixes. Fold one in only where an item rewrites that code anyway.
- If something here conflicts with what you find in the code, or an open point blocks you, ask me. Do not guess.

## Start

1. Read the files named at the top, then `docs/ux/shell.md`, `docs/ux/theme.md`, `docs/ux/interaction.md`, `docs/ux/menu-layout.md` and `docs/ux/design-audit-2026-11.md`.
2. Add Phase U to the checklist and show me the item list before building.
3. Do U0, show me the spec changes, then go on with U1.
