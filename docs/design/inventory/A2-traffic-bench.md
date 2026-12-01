# L2 — Traffic, Held, Bench, editor, render (UI inventory lane 2)

Code read on worktree `design-overhaul` (= main @ 1140e381, 2026-11-27). Paths
relative to `crates/hexe-tui/src/`. Code research only; nothing run.
Old audit = `docs/ui-audit/2026-11-24/` (inventory.md §5–9, §16–17, §20–21).
`PLANNED` = in docs/comments, not built. `⚠` = gap / likely design issue.
`✎` = old audit now wrong.

## 0. Cross-cutting facts for this lane

| Topic | Fact | Source |
|---|---|---|
| Width levels | `<100` one column; `100–149` list│exchange (list = max(56, 48 %)); `≥150` rail(17+1)│list(62)│exchange; list min 44, exchange min 36 | `shell/levels.rs:22-36,78-101` |
| Generic stack | Any `Split::Cols` PaneSet stacks below **80** cols (`STACK_BELOW`); min pane 6 cols/3 rows | `tools/mod.rs:92,687` |
| Tab registry (NEW since audit) | Every tab has a `DESCRIPTOR` (title, keymap ctx, layout key, lens placements, bench flag, Go rows). Bench = Recast + Ritual only (`bench: true`); Transmuter/Comparer/Dashboard are "places" (lens menu `Go to …`, Go menu right column) | `tools/descriptor.rs:1-160`; e.g. `tools/proxy/mod.rs:2049` |
| Go menu letters (lens) | `t` Traffic, `h` Held, `r` Recast new item, `i` Ritual new item, `u` Transmuter (`tab.select.7`), `c` Comparer (`tab.select.8`), `1`–`9` bench items | `assets/keymap.default.toml:1012-1064` |
| Message editor | One widget everywhere (`editor/mod.rs`), Http / Text / Hex `ViewMode` (`:115`) | §8 below |
| Lens message views | Request switch `brief raw hex`; response switch `raw hex render` (render only when `[render]` enabled) | `tools/peek.rs:140-170`, `tools/proxy/lens_render.rs:1-3` |
| Selection verbs (P0.1) | Editor/Render menus get `Send to Transmuter`, `Quick Cast…` (requests only) as rows + `Selection ▸ Pipe to shell… / Set variable…` from one registry | `verbs.rs:120-200`, `menu.rs:1185` |
| Scry (shared compare overlay) | App-level overlay (not `Overlay` enum), ctx `[scry]`. Anchor `scry.anchor` `shift+f12`, compare `scry.compare` `ctrl+f12`. Sources: Proxy history detail, Recast attempt; marks: Ritual results, Scanner. Full-screen <100 cols, else 90 %×85 % centred | `scry/mod.rs:1-40,73`, `scry/render.rs:163`; keymap `:1252-1272` |
| Hit targets used | proxy: Pane Row Button ReleaseButton Backdrop; recast: +Label PaneGutter Point Overlay; ritual: Row Label Overlay; comparer: Row; render_view: Button; context line (shell): Button Label PaneGutter Row | grep of `HitTarget::` |
| Editor find | **Still not built** (no action, no binding). Keymap comment says "alt+f in editors" but `alt+f` = `findings.create_from` fallback | keymap `:54`, `:181` ⚠ |
| Cauldron | **No UI.** Only references: Cast Settings "Transmute selection" picker is "the selection transform Cauldron N4 reuses" | `tools/cast_settings/mod.rs:20`, `editor/mod.rs:656` — PLANNED (`docs/ux/cauldron.md`) |

### Chord shadowing inside this lane's contexts (from keymap; local ctx wins)

| Chord | Global meaning | Shadowed in | Local meaning |
|---|---|---|---|
| `ctrl+shift+t` | `transmuter.send_to` | `[recast]`, `[transmuter]`, `[websocket_message]` | reopen tab / view cycle / hex toggle ⚠ (Send to Transmuter unreachable by key from Recast) |
| `ctrl+shift+k` | — | `[proxy]`,`[recast]` fix CL; `[ritual]` cancel; `[transmuter]` decode as | 3 meanings |
| `ctrl+shift+a` | `apprentice.toggle` | `[ritual]` | add § |
| `ctrl+shift+m` | `canary.show` | `[ritual]` | pause |
| `ctrl+shift+b` | `findings.create_from` | `[comparer]` | compare bytes |
| `ctrl+shift+w` | `proxy.show_websockets` | `[comparer]` | compare words |
| `ctrl+shift+h`/`e`/`s` | show history / render toggle / scanner | `[transmuter]` | hash / encode / smart decode |
| `ctrl+shift+,` `.` | — | recast history, ritual views, comparer/scry diffs | step |

---

## 1. Traffic lens

Lens placements: `tools/proxy/mod.rs:2061-2084` (Traffic home = `proxy.show_history`; views `proxy`, `sockets`), `tools/logger/mod.rs` DESCRIPTOR (view `all`). Context line switcher `proxy  sockets  all`.

### 1.1 Traffic › proxy (HTTP history list)

| Field | Value |
|---|---|
| Struct | `Proxy` `tools/proxy/mod.rs:245`; `View::{Intercept,History,WebSockets}` `:234` |
| Render | `tools/proxy/render.rs:218 render` → `:295 render_history_view` → lens `:324 render_history_lens`; list `lens_list.rs:870 render` (plan `:429`); classic table `render.rs:487 render_history` |
| Handler | `mod.rs:2700 handle` → `:1049 handle_apis` → `:1152 dispatch`; row actions `:811`, marked `:924` (✎ audit said 2641/1005/1107) |
| Context line | `render.rs:117 history_line`: lens chip, crumbs (folded columns), filter slot, chips `2xx 3xx 4xx 5xx static scope` (+`params`, `mime:` while set; `LENS_CHIPS` `:67`), `N new` badge, count |
| Reach | `lens.traffic` (Go `t`); `proxy.show_history` `ctrl+shift+h`/`alt+shift+h`; switcher `proxy`; rail Traffic block; Show in Traffic pivots land in **Logger** (all), not here (§1.5) |
| Keymap ctx | `list > history > proxy` (filter: `text_input > …`) |

Anatomy (lens):
```
<100:  [ctx line]
       list (whole body) ─────────────── (peek: rule + ≤10 rows, list keeps 5; side-by-side parts ≥110 cells of peek width)
       Enter → opened exchange replaces body: request │ response (cols if body ≥80 else stacked; rr_split 50 %, resizable)
100–149: list (max(56,48%)) │ exchange column (request top ½ / response bottom ½)
≥150:  rail 17 │ list 62 │ exchange column (rest)
```
Classic: strip row ` Intercept N  HTTP history  WebSockets history ` (`render.rs:242`), filter bar row, `Split::Rows 55/45` history/detail, detail request│response 50/50 (side by side ≥80 or `rr_cols` override).

Lens list columns (`lens_list.rs:93 PROXY_SET`): marker(2: `▸`, highlight `●`, comment `*`) `#` Method Host Path Status Size | optional, shed from right: size bar(4), Type(4), Time(5) | toggle extras (header menu): Title, TLS, UTC, Tool, Comment. Constant columns fold into context-line crumbs (facets, off-thread). Path never <32 while an optional remains. Minimap in last cell when clipped.

| State | How reached | What shows (file:line) |
|---|---|---|
| Empty | fresh project | `No traffic yet / Point your browser at {proxy.listener} / Get the CA certificate at {proxy.cert_url} / {proxy.intercept_toggle} toggles intercept / Select a row · {graph.pivot_open} pivots…` (`mod.rs:126-131`) + `Recast and Ritual requests are in Logger` (`render.rs:524`) |
| Loading | startup / filter change | `Loading history…` (`render.rs:609`) |
| Error | store unavailable | `History unavailable` + reason (`render.rs:600`) |
| Filtered to zero | filter/chips | `No matching items / N items hidden by the filter` (`render.rs:631`) |
| Populated / overflow (10k–100k rows) | — | windowed cache (`table.rs`), `go to id…` beyond window `seek` (`mod.rs` `seek: SeekLoad`), minimap, folded crumbs stable while scrolling |
| Proxy stopped | port in use | ⚠ list empty-state still says "Point your browser at …"; only status bar says `Proxy stopped (why) · palette: Restart proxy` (`app.rs:314`, `ui/status_bar.rs:636`) |
| Filter editing | `/` | `{key} ` prefix (`bodies:` when search-bodies), placeholder `url, host or header text` (`render.rs:83`), 150 ms debounce, Enter apply/Esc restore |
| Comment editing | `c` | `Comment {id}: ` field in filter slot (`render.rs:144`) |
| Marked rows | Mode menu `m` (Mark rows) | `+` marker; `Act on N marked` menu `mod.rs:2236` |
| Peek open | `v` (<100) | `LIST_HINTS_PEEKING` (`peek.rs:194`); `Too short for a peek` toast |
| Exchange beside | ≥100 | `v` focuses the column instead of peeking (`peek.rs:437 previewing`) |

Local keys `[history]` (`keymap:418`): `space` Space menu, `h`/`H` highlight, `c` comment, `delete` delete, `s`/`S` sort, `x` clear filter, `v` peek; `[list]` nav + `/` + `.` pivot; Enter open, Esc back.
Mouse: Row click select, double-click/Enter open; header Button sorts (right-click → header menu `mod.rs:1803`); chips/badge Buttons; crumbs → crumb menu (`lens_list.rs:325` `Show column X` / `Copy <v>`); list│exchange `│` is PaneGutter (drag resizes, `peek.rs:547`).

Menus: row menu `mod.rs:1748` = Send to Recast, Send to Ritual, Send to Transmuter, Send to Comparer (request)/(response), Copy URL / curl / HTTP, Highlight ▸, Comment…, Delete…; pivot section prepended by app (`menu.rs:1328 pivot_entries`).
Dialogs: `Delete history item?` (`mod.rs:904`); marked: `Delete N requests?`.

Pivots out: Send to Recast `ctrl+r` (opens preloaded tab, never sends); Ritual `ctrl+i`; Transmuter (menu; `ctrl+shift+t` global); Comparer (menu / Space ▸ Act); Scry anchor `shift+f12` then compare `ctrl+f12` (source = loaded row, `mod.rs:2579`); Pivot `.` (graph: Show in Map, Related, Evidence…); Finding `ctrl+shift+b`; Quick Cast (editor menu, request only); Insertion points `F9` (request pane focused only, `mod.rs:2521`).

### 1.2 Traffic exchange (opened / column) and peek

| Item | Source |
|---|---|
| Lens message pane | `tools/proxy/lens_render.rs:19 render_message` (header rule L18: `Request · size`, `Response · size · time`, status only when line 1 scrolled off) |
| Peek | `tools/peek.rs:1014 render` (✎ audit `:1007`); constants `:58-70` (MAX_ROWS 10, LIST_MIN 5, MIN_ROWS 3, SIDE_BY_SIDE 110) |
| Lens state | `peek.rs:284 TrafficLens` (peek, exchange, req_view, resp_view, list_pct, level, fold) |
| Rects | `peek.rs:340 TrafficLens::rects`; focus order `proxy/mod.rs:1505` (exchange: req,resp; column: list,req,resp) |
| Open/close | `mod.rs:1414 open_exchange` (focus REQUEST), `:1426 close_exchange` (peek reverts to raw) |
| Brief view | `tools/brief.rs:213 draw` (start line, unfolded headers, `+N name · name` fold line from `[ui] brief_fold_headers`, body); read-only; hard-coded scroll keys `peek.rs:247 brief_key` |

| State | Shows |
|---|---|
| No selection | `No request selected` (`render.rs:399`); classic `No request selected / Select one in HTTP history / {recast.send_to} Recast · {ritual.send_to} Ritual` (`mod.rs:145`) |
| Loading | `Loading {id}…` (previous row kept in column until new lands) |
| Load error | `Cannot show {id}` + reason (`render.rs:401`), not re-asked until reselected |
| No response | outcome line + `Only the request was recorded` (`render.rs:1226`) |
| Large (>256 KiB) | editor gets cut copy; caveat `Showing first 256 KiB of N` (`render.rs:1097`, `VIEW_LIMIT mod.rs:120`); render view uses full message |
| Binary / encoded body | editor hex view, caveat `Binary body · hex view` / `gzip body · hex view, not decompressed` (`editor/status.rs:324-331`) |
| Non-UTF-8 | `\xNN` escapes, encoding `non-UTF-8` |
| Read-only | all Traffic editors; edit → toast `Read-only message` |
| Enrichment | muted `derived · …` line above request (`render.rs:1086`) |
| Peek view toasts | `The peek shows brief or raw · Enter for hex`, `Open a peek or an exchange first`, `Brief is for the request · raw or hex here` (`peek.rs:172-179`) |
| Classic | `Peek and views need [ui] shell = "lens"` |

Keys: `view.brief/raw/hex` (palette + switch clicks; **no chords**); `Esc` back; `Tab` cycle panes; `render.toggle` `ctrl+shift+e`, `render.cycle` `f6`/`alt+n`; editor ctx `[editor]`.
Resize: exchange request│response gutter (boundary 1); list│column (boundary 0). Peek not resizable (`peek.rs:588 no_split_reason`).

### 1.3 Traffic › sockets (WebSockets)

| Field | Value |
|---|---|
| Render | `tools/proxy/websockets.rs:1201 render` (lens: table + peek; classic `Rows 55/45`) ; table `:1301`; bar `:1402`; message `:1509`; ctx line `:1244` |
| Handler | `websockets.rs:728 handle` |
| Reach | switcher `sockets`; `proxy.show_websockets` `ctrl+shift+w`/`alt+shift+w` |
| Columns | `# Conn Dir Type Length UTC Flags URL` (`:1030 widths`) |
| Chips | direction / type / edited / hex / clear (`:1178`) |
| Keys `[websockets]` | `t` direction, `m` kind, `e` edited, `b`/`alt+t` hex, `x` clear, `v` peek, `space` menu; `[websocket_message]` `ctrl+shift+t` hex |

States: Empty `No WebSocket messages yet / Open a page that uses WebSockets through {proxy.listener} …` (`:73`); `Loading…`; `No matching messages`; `WebSockets history unavailable` (`:1360`); titles `· newest N` / `· N matching`; viewer `No message selected`, `Empty message` (`:1530`), `Cannot show {id}`, `This message was deleted` (`:554`), close frames captioned (`:971`); hex auto for binary.
⚠ No exchange column / width levels: sockets stays table+peek at 120/200 (only `peek::split`). ⚠ No connections list; WS intercept only via Held menu toggles + palette (`proxy.intercept_ws_to_server/client`, unbound).

### 1.4 Traffic › all (Logger)

| Field | Value |
|---|---|
| Struct/handler | `tools/logger/mod.rs` `handle :2045` (✎ audit `:897`), menu `:1933`, render `:2187` |
| Render | `tools/logger/render.rs:175` → lens `:203 render_lens` (same peek/exchange/column machinery as Traffic; list = `lens_list::render(LOGGER_SET)` `:618`) ; classic `:580 render_log` |
| Columns (lens) | `LOGGER_SET` `lens_list.rs:118`: `# Tool Method Host Path Status Size` + bar/Type/Time; Tool folds when one source filtered (✎ audit listed classic `# UTC Tool …`) |
| Ctx line | crumbs, filter (structured: `host:` `method:` `status:` `source:`), count noun `flows`, `at/m` position (`render.rs:790-910`) |
| Chips | sources `proxy recast ritual ffuf` + `scanner`/`ext` only while on (`render.rs:134-142`), status, toggles, `clear` |
| Border buttons | ` pause `/` resume `, ` clear… ` (`render.rs:456`) |
| Keys `[logger]` | `p`/`alt+p` pause; `[history]` keys apply; `logger.clear`, `logger.show_all`, `logger.filter.*` unbound (chips/menu/palette) |

States: Empty `Nothing logged yet …`; Paused `Logging paused / N requests left out so far / {key} resumes` (`render.rs:565`, title marked `mark_paused :532`); Cleared `Log cleared / New requests from every tool appear here / Right-click › Show cleared and paused requests` (`:572-574`); `Loading the log…` (`:687`); `Log unavailable` (`:678`); `No matching requests` (`:705`). Dialogs `Clear the log?` (`mod.rs:616`), `Delete this request?` (`mod.rs:1024`).
Menu: Clear the log…, Show cleared and paused requests, Comment…, Delete…, sort rows (`mod.rs:1644-1719`) + send entries.
Missing vs proxy view (confirmed): no Render (no `render_source`), no Insertion host, no Scry source, no Mark rows (`marks_supported` default false).
⚠ No `apprentice` source chip although `ToolSource::Apprentice` rows (agent sends, listener 8081) land here (`logger/actions.rs:14-28`); only `source:apprentice` text term.
NEW (UA2): **Show in Traffic** from Findings/Comparer/Canary/Scanner selects the row here with evidence marked, opens exchange on the marked side; deleted row → "no longer exists" toast (`logger/mod.rs:767`).

### 1.5 Pivot destinations into Traffic

| From | Action | Lands |
|---|---|---|
| Comparer item | `comparer.show_in_traffic` (menu first row, `comparer/mod.rs:943`) | Logger row |
| Findings evidence | `findings` ShowInTraffic | Logger row + mark |
| Canary hit | HitShowInTraffic | Logger row |
| Graph pivot | `AppRequest::ShowLoggerFilter` | Logger with structured filter |

---

## 2. Held lens (Proxy intercept)

| Field | Value |
|---|---|
| Render | `tools/proxy/intercept_render.rs:47 render`; rects `:34` (toolbar 1 row │ message fill │ Pending = rows+2, ≤ ⅓ height, ≥3) |
| State/handler | `tools/proxy/intercept.rs` `InterceptView`, `:1390 handle`; Forward/Drop via `mod.rs:1108 intercept_cmd` |
| Ctx line | `Held · proxy <listener> · N pending` (`render.rs:93-101`) |
| Reach | `lens.held` (Go `h`); `proxy.show_intercept` `ctrl+shift+i`/`alt+shift+i`; status `N pending`; "Request intercepted" toast names the key |
| Keys | global `ctrl+t` intercept toggle, `ctrl+f` forward, `ctrl+d` drop (act only here; elsewhere a toast says where to go); `[proxy]` `ctrl+shift+k`/`alt+k` fix CL; editor keys |
| Ctx | message `editor > proxy`; Pending `list > proxy` |
| Width | No lens adaptation: same layout at 80/120/200 (no exchange column, no rail-specific form) |

Anatomy:
```
toolbar:  [ Forward ] [ Drop ] [ Forward all ]  ·  [ Intercept is on|off ] [ Responses on|off ]
message:  "Intercept · request 2 of 3 · edited"  (editable editor; WS: "WebSocket message to server/client")
Pending · N   (rows; click selects)
```
Buttons are `ReleaseButton` (drag-off cancels) (`intercept_render.rs:82-90`).

| State | Shows / how |
|---|---|
| Off | `Intercept is off / {toggle} turns it on / Requests then wait here to be edited` (`intercept.rs:150-152`) |
| On, idle | `Intercept is on / Waiting for requests to {proxy.listener}` (`:156`); with responses `Waiting for requests and responses` (`:162`) |
| Pending empty | `Nothing pending` (`intercept_render.rs:438`) |
| Loading | `Loading the message…` (`:347`) |
| Edited | title `· edited`; leaving → `Edits discarded · …` toasts (client gone / timed out / forwarded / dropped / left queue) (`intercept.rs:523-528`) |
| Framing warning | border `! Content-Length 12 ≠ body 15 · <key> fixes` (`intercept.rs:366-381`, `intercept_render.rs:384-416`) |
| Too large | `Too large to edit · it is sent unmodified` (`intercept.rs:569`) |
| Empty edit | `The message is empty · nothing was sent` |
| Proxy starting | `The proxy is still starting` |
| Turn off with edits | `Sent N edited messages · intercept is off` |
| WS toggles | `WebSocket messages to servers: intercepted` / `… pass through` (`:578-584`) |

Menu `mod.rs:1894 intercept_menu`: Forward, Drop, Forward all, Fix Content-Length, WS toggles, then editor entries (message) or send/Comparer/copy-as (Pending). Request-only rows disabled for responses/WS (`A_RESPONSE`).
Pivots: Send to Recast/Ritual/Comparer from Pending; ⚠ Insertion points not on intercepted request (`mod.rs:2521` History only — "Intercept editing is a follow-up"). PLANNED: intercept rules UI.

---

## 3. Recast (bench)

| Field | Value |
|---|---|
| Struct | `tools/recast.rs` `Recast`; panes `PANES` `:226-239` (✎ audit `:224-241`), `Split::Cols 50/50` (`:543`) |
| Render | `recast.rs:2318 render` (✎ `:2224`) → `tools/recast/render.rs:47 render`; lens request `:1211`, lens response `:1425`, classic request `:907`, classic response `:1736`, modal `:1941` |
| Handler | `recast.rs:2222 handle` (✎ `:2128`) → `:2789 handle_action` (✎ `:2614`); menu `:1991` (✎ `:1924`), tab menu `:983` |
| Reach | `recast.switch_to` `ctrl+shift+r`/`alt+shift+r`; `recast.send_to` `ctrl+r` from any message (opens tab, never sends); Go `r` (new item), Go `1`–`9` bench item; rail bench (Recast tabs + group tree); lens menu `Go to Recast` (Place) |
| Keymap ctx | `editor > recast` (request/response), `text_input > recast` (target/rename), `cast_settings > recast`, `recast_group > recast` |

Anatomy (lens):
```
ctx line: [Recast] switcher "1 GET /x ↻|✗|•" ·A …  · to https://host  · attempts strip [1 200][2 302][↻][draft]
action bar: [ Cast ]/[ Cancel ]  [ Cast group ] <chip ▾>  [ Follow redirect ]  …  [ Group… ] [ Cast Settings ] [ + New ]
(template notice row, only for tabs opened from a URL)
request │ response            (side-by-side ≥80 area cols, else stacked; ratio resizable)
  └ Cast Settings: under response (≥13 rows slot; 45 %→≤60 %, min 9) │ 3rd column when Recast area ≥182 │ deck covering response when short+focused
```
Classic: tab strip row (`render.rs:638`), target bar row (`:741`), bordered panes, no action bar, no bench/groups UI.

Width: 80 → request│response side by side (≥80), Cast Settings under response; 120 → same; 200 (area 182 with rail) → 3 columns ⅓ each, request│response gutter not recorded (`render.rs:300-306`).
Action bar give-way ranks (`bar.rs:110-130`): chip mode 10 → chip position 20 → `+ New` 30 → Cast Settings 40 → Follow 45 → Group… 50 → chip name 60 → chip 70 → Cast group 80; `[ Cast ]` never drops.

| State | Shows / how |
|---|---|
| No tab | placeholder panes `No request yet / {recast.send_to} on any message sends it here / Or paste a request or curl command`; `No response yet / Appears after you send the request` |
| Target unset | ctx line `not set · {k} or click to set it` (`render.rs:516`); cast → `Set the target first · Enter sets it` |
| Target editing | field in ctx line (`Field::Line`), `ctrl+l` or click |
| Template tab | notice row `Template: #12 GET … · Cookie carried`; diverged after edit (`render.rs:828`); picker `alt+t` (`template.rs`) |
| Draft edited | tab marker `•`; title `Request · size`, `· auto length` |
| In flight | `Sending… / {nav.cancel} cancels`; title status clickable Button → `RecastCancelSend`; attempt `↻` |
| Cancelling | `Cancelling… / Waiting for the connection to close` (`render.rs:1859`) |
| Failed | `Request failed / err / Check the target and send again`; status `✗ Failed` / `✗ Timed out` (`:1629-1631`); tab `✗` |
| Response settled | lens response rule with status line (`:1613`), raw/hex/render switch |
| Body not kept | `⋯ body in Traffic #12` (`:1551 not_kept_line`) |
| h2 fallback | `! sent as HTTP/1.1 · server did not offer h2` (`:1005`) |
| Vars not filled (NEW, P0.2) | request caveat `! <name> not filled · reason` / `! vars not filled · scope|[target]`; title `Request · vars <tag>` (`:1092-1123`, `:1288`) |
| Group member not sent | `Not sent / why` (`:1870`) |
| Scry anchor | `Response · A`, tab `·A`, attempt badge (`:1463`, `:568`) |
| Change marks | `▎` warn gutter on lines differing from `original` (lens only) (`render.rs:1356`, core `recast::marks`) |
| Placeholders | `{{name}}` underline info/warn, status `! no item captures n` (`recast/vars.rs:1-20`) |
| Large/binary | editor rules (§8); request editable except hex body (`The hex view is read-only`) |
| Modals | Rename (`Enter renames · Esc cancels`, `Leave it empty to use the request line`), Paste (`Paste a curl command or raw request now`, `Use your terminal's paste (Ctrl+Shift+V, Shift+Insert)` ⚠ hard-coded keys) (`render.rs:1958-1979`) |

Keys `[recast]` (`keymap:275`): `ctrl+space`/`f5` cast; `ctrl+shift+,/.`·`alt+←/→` history; `ctrl+,/.` tabs; `ctrl+n` new; `ctrl+w` close; `ctrl+shift+t` reopen; `f2` rename; `ctrl+l` target; `alt+t` template; `shift+f5`/`f17` cast group; `ctrl+f5` group dialog; `ctrl+shift+f5` collapse; `shift+f7`/`f19` Cast Settings (global); unbound: duplicate, title restore, cancel (Esc while sending), paste-as-tab, auto CL, follow redirect, group rename/delete/mode/marked/remove.
Mouse: switcher items (click select, double-click rename, middle close), target slot, attempts (Button per attempt), bar buttons, chip → mode menu, bench rows (rail) with right-click bench menu, PaneGutter (req│resp, resp│settings), insertion `Point` cells.
Menus: tab menu (Rename, Restore title, Duplicate, Close, Close other tabs, Reopen closed, New tab `recast.rs:983`); empty-area menu (New tab, Paste as tab, Reopen); request pane: Cast request, Fix Content-Length, Fix Content-Length on cast ✓, editor entries; response: Mark as A / Compare with A (Scry) (`:2087`); with selection: Edit decoded…, Transmute selection…, Copy decoded (`:2098-2106`).
Dialogs: `Close tab?` (`recast.rs:852`), `Close N other tabs?` (`:948`), `Follow redirect?` (`recast/settings.rs:934`).
Pivots out: Send to Ritual / Comparer / Transmuter (menu), Scry anchor, Insertion `F9` (request focused, `recast.rs:1604`), Quick Cast…, Finding, graph pivot (`recast.rs:1573 graph_node`).

### 3.1 Groups + group dialog (lens only)

| Item | Source |
|---|---|
| Chip | `recast/group.rs:276 chip` (`group name · k of n · mode ▾`, tone) |
| Mode menu | `group.rs:316` (+ Rename group…) |
| Bench menu | `group.rs:365`: Cast group, Rename group…, Change mode…, Collapse/Expand, Group…, Delete group…, Remove from group / Add to group… |
| Dialog | `group.rs:1710 render_dialog` → Add `:1785` (target group or New group…, Name, Mode, `Nothing is sent.`, Add / Move and add), Edit `:1958` (Name, Mode, Cookies shared, items w/ scope + per-item cookies, Captures), capture sub-form `:2288` (Name/Where/Expr, `Add capture`); buttons Done/Cancel/Remove this item/Delete group (`:2275`) |
| Confirms | `Delete group?` (`:720`), `Cast group?` with out-of-scope list → `Cast anyway` (`:1218-1238`) |
| Keys `[recast_group]` | `shift+↑/↓` move item, `delete` remove (provisional) |
| Toasts | `Not in a group · {recast.group_dialog} adds it` (`:1244`), `Nothing marked`, `Added … · nothing sent`, `Not cast · e`, `Items use different hosts · one connection per host` |
| States | empty group `no items · Done deletes the group`; caps 16 members/64 groups/8 captures (`Up to N captures per item` `:1357`); status line `Recast › <group> · k of n` (`render.rs:550`) |
| Classic | ⚠ no group UI (bar/bench/dialog chip lens-only); keys still bound |

### 3.2 Cast Settings pane (= the spec's "Inspector")

✎ Name: code and UI say **Cast Settings** everywhere (`cast_settings/mod.rs:1-2` "the pane the brief calls the Inspector, named Cast Settings by the user"); CLAUDE.md still says "Inspector".

| Field | Value |
|---|---|
| Render | `tools/cast_settings/render.rs:41 pane`, `:341 dialog`, edit dialog `:445`, picker `:516` |
| Model | `cast_settings/mod.rs` `View::{Selection,Request,Response,Options}` `:69`; state `:521` |
| Host side | `tools/recast/settings.rs` (focus cycle `:243`, resize `:474`) |
| Reach | `cast_settings.toggle` `shift+f7`/`f19`; `[ Cast Settings ]` |
| Keys `[cast_settings]` | `j/k` rows, `enter` activate, `h/l` + `1`–`4` views, `e` edit decoded, `t` transmute, `y` copy, `esc` back, `ctrl+enter`/`alt+enter` apply; `space` menu |
| Rule title | `Cast Settings · response · {key}` / `Settings` short (`render.rs:80-84`) |

States: Nothing selected `Nothing selected · select bytes in the request or response, or open the request view`; `No request here yet · Ctrl+N opens an item` ⚠ hard-coded key (`mod.rs:965,1164`); `Waiting for the response…`; `The last cast failed · …`; `No response yet · cast the request`; `decoding…`; `Too large to decode here · … [ Send to Transmuter ]`; too short `Make room · drag the splitter or Shift+F11` ⚠ hard-coded (`render.rs:93`); deck "covers the response" with way-back key on rule.
Dialogs: Edit decoded (`encodes back through …`, Apply/Cancel, `Enter applies · Esc cancels`; refusal `Decoded value is over 4 KiB · use Transmuter`); Transmute selection picker (filter, chain, ops, preview, `Copy result` / `Open in Transmuter` / Cancel / Apply).
Options view: HTTP/1.1 │ HTTP/2, Follow redirects (`cast_settings.http_version`/`follow_redirects` unbound).

---

## 4. Ritual (bench)

| Field | Value |
|---|---|
| Struct | `tools/ritual/mod.rs`; per-view PaneSets `:692-697`: Positions `Cols 60/40`, Payloads `Rows 100`, Options `Rows 100`, Results `Rows 50/25/25` (layout overridden by `results_layout`) |
| Render | `ritual/mod.rs:3305` (✎ `:2899`) → `ritual/render.rs:158`; areas `:62`; strip `:336`; ctx line `:471`; views strip `:527`; target `:684`; points `:784`; form `:926`; results `:1225`; progress `:1646` |
| Handler | `ritual/mod.rs:3278 handle` (✎ `:2873`); menu `:3128` |
| Reach | `ritual.send_to` `ctrl+i`/`alt+i` from any message (selection → §); Go `i` (new item); bench rows; lens menu `Go to Ritual`; Quick Cast runs through Ritual (`mod.rs:765-1194`) |
| Ctx | `editor > ritual`, `list > ritual`, `list > results > ritual`, `list > payloads`, `text_input > ritual` |

Anatomy:
```
ctx line (lens): [Ritual] switcher "3 POST /login ⏸|↻|?|✗" [+] · N results
views strip:  Positions  Payloads  Options  Results N   <state>  ▶ Start | ⏸ Pause | ▶ Resume | ■ Cancel   (buttons drop as a whole)
Positions:  target row / template editor (§ overlays) │ positions list "Positions · <attack type>" [Add §][Clear §][Auto §]   (stacks <80)
Payloads:   form "Payloads · <estimate>"  set ‹k of n›, Type, params, processing rules
Options:    form (Concurrency, delay, Timeout, Retries, Redirects, Grep match/extract)
Results:    table (top %, resizable) / request │ response (side by side ≥80 body cols else stacked; resizable)
```
Attack types: Sniper, Battering ram, Pitchfork, Cluster bomb (`hexe-core/src/ritual/attack.rs:60`). Payload kinds: Simple list, Wordlist file, Numbers, Case modification, Character blocks, Null payloads, Oracle payloads, **Byte range** (NEW vs audit) (`setup.rs:66-73`). Rules: prefix/suffix/replace/skip/URL-/Base64-/HTML-encode… (`setup.rs:548`).
Results columns (`render.rs:1141`): `#`, Status, Length, Diff(2), Signal(2), [Interactions], optional Time/Words/Lines/Grep…/Error/Extract, Payload (rest). **NEW (QC3)**: Diff/Signal/Words/Lines columns + diff legend on the rule (`:1255`, `:1511`); chips `2xx 3xx 4xx 5xx error match hits outliers clear` (`actions.rs:113-118`; ✎ audit lacked `outliers`).

| State | Shows |
|---|---|
| No tab | `No attack yet / {ritual.send_to} … / The selection becomes a payload position` (`mod.rs:186-215`) |
| No positions | `No positions yet / Select text in the template / and press {ritual.add_point} / or {ritual.auto_points}…` (`render.rs:872`) |
| Starting / confirming | `Starting…`, `Confirm the target` (`render.rs:573-574`) |
| Running / paused | progress bar + `37/300 · paused`; tab marker |
| Not started | `Not started / why` (`render.rs:1303`); toasts `Set the target first · Enter sets it`, `Add a § first · {ritual.add_point} adds one`, `Still checking the wordlist`, `Set N: …` |
| No results | `No results yet / Each payload's status, length and time appear here` (`mod.rs:227`); `Waiting for the first response`; `Confirm the target to start` |
| Filtered | `No matching results / N hidden · {ritual.filter.clear} clears filters` (`render.rs:1287`) |
| Table full | toast `Ritual #N table full · later results are only in history` (`mod.rs:1222`) |
| Ended | `Attack #N finished` (+ `N outliers`), `cancelled`, `failed · why` |
| Viewer | `Select a result`, `Loading…`, `No response`, `This row is not in history`, `Not recorded (history is off)` (`mod.rs:1490-1557`) |

Dialogs: `Attack a host out of scope?` (`mod.rs:734`), `Fire a Quick Cast out of scope?` (`:772`), `Replace N results?` with body `The requests stay in Proxy › HTTP history` ⚠ **wrong**: Ritual rows are in Logger/Traffic › all (`mod.rs:793`); `Close tab?` (attacking / has results).
Keys `[ritual]`: `ctrl+enter`/`f4` start, `ctrl+shift+m`/`alt+p` pause, `ctrl+shift+k`/`alt+k` cancel, `ctrl+shift+a`/`alt+a` add §, `ctrl+shift+x` clear §, `ctrl+shift+u` auto §, `ctrl+n`/`ctrl+w`/`f2`/`ctrl+,/.` tabs, `ctrl+l` target, `ctrl+shift+,/.` views; show_* views unbound. `[results]`: `s`/`S` sort, `x` clear filter, `i` interactions, **`m` mark A/B for Scry, `b` compare baseline, `o`/`O` next/prev outlier** (NEW, provisional).
Menus: template (Add §, Clear §, Auto §, Auto § incl. headers, Start, editor entries); results (Send to Recast/Ritual, Comparer, Copy payload, Show Oracle interactions (per set), Copy as, Pause/Resume, Cancel, **Compare with baseline, Mark as A/B for compare, Compare with A** `mod.rs:3500-3560`); tab menu.
Pivots out: results → Recast/Ritual/Comparer/Scry; Oracle tab filtered by payload (`i`).

---

## 5. Transmuter (place, not bench)

| Field | Value |
|---|---|
| Render | `tools/transmuter/render.rs:207 render`; layout `:37` (window of panels, `▲ N more above`/`▼ N more below` rows); bar `:87` |
| Handler | `transmuter/mod.rs:1394 handle` (✎ `:953`), menu `:1299` (✎ `:1012/:1052`) |
| Panels | Input + Output 1–9 (`mod.rs:76-102`), `MAX_PANELS` 10; `Split::Rows 100` rebuilt per count (`:346,:453`) |
| Bar | view chips Text / Hex / JWT, `Decode as ▾` `Encode as ▾` `Hash with ▾` `Smart decode` (short labels, drop rightmost) |
| Reach | `transmuter.send_to` `ctrl+shift+t`/`alt+shift+d` (⚠ shadowed in Recast/Transmuter/WS message); menus "Send to Transmuter"; Go `u`; lens menu Place; Cast Settings `Open in Transmuter` |
| Keys `[transmuter]` | `ctrl+shift+k`/`alt+d` decode, `ctrl+shift+e`/`alt+e` encode, `ctrl+shift+h`/`alt+h` hash, `ctrl+shift+s`/`alt+s` smart, `ctrl+shift+t`/`alt+t` view cycle; remove step / clear unbound |
| Width | stack only (rows); bar shortens |

States: `Nothing to decode yet / Type or paste text here`; `No output yet / Pick a transform in the panel above`; `This transform failed / reason / Pick another one in the panel above`; `Waiting for the step above / A transform further up failed`; `Working on N`; `Empty result / The transform produced no bytes` (`render.rs:166-201`). Toasts: `Looks like a JWT · showing the JWT view`, `Nothing to decode · no known encoding`, `Smart decode · N steps`, `Transmuter holds 10 panels · remove a transform`, `Loaded X into Transmuter · nothing sent`, `No JWT in this panel`, `Transmuter job failed · see the panel` (`mod.rs:644-871`). Clear has no confirm.
Panel modes map to editor `ViewMode::Text/Hex` (+ JWT view `transmuter/jwt.rs`).

## 6. Comparer (place) + Scry overlay

| Field | Value |
|---|---|
| Render | `tools/comparer/render.rs:550 render`; layout `:80 layout_in` (lists ≈35 % clamped 5–12 rows, bar 1 row, diffs rest; each pair halves side by side, stacked <80); lists `:342`; diff `:441`; **unified `:519` (NEW)**; bar `:270` |
| Handler | `comparer/mod.rs:1336 handle` (✎ `:835`), menu `:1196` |
| PaneSet | 4 panes (list1, list2, diff1, diff2) `Rows 25×4` placeholder (`:259`); `lists_split` resizable |
| Bar | ` Compare:` words │ bytes, `◂ n/N ▸`, Text │ Hex, kind chips, `coarse` warn, `Identical` |
| Reach | `comparer.send_to`/`send_response_to` (unbound; menus, Space ▸ Act); Go `c`; Scry `c` "to Comparer" |
| Keys `[comparer]` | `ctrl+shift+w`/`alt+w` words, `ctrl+shift+b`/`alt+b` bytes, `ctrl+shift+.`/`,` diffs, `ctrl+shift+t` view; layout/swap/remove/clear/show_in_traffic unbound; Enter in list compares words |

States: `Nothing to compare yet / Use Send to Comparer on two messages / Or paste text here`; lists `No items yet / Both lists show every item`; `No comparison yet / Pick item 1 and item 2 above`; `Comparing…`; `Not compared / reason / Compare bytes, or smaller items` (`render.rs:485-509`); unified title `Unified diff · #a ↔ #b · - #a  + #b` (`:532`). Toasts `Needs two items · Send to Comparer adds one`, `Items are identical`, `Last/First difference`, `Removed #id · comparison cleared`, `Added #id`. Clear no confirm.
Menus: list (**Show in Traffic** first — NEW UA2 `mod.rs:943`, Compare words/bytes, Swap, Remove item, Clear); diff (Next/Prev, Show as text/hex, **Show unified / side by side** NEW `:1007`, Copy, sends, Line wrap).

Scry overlay (not in old audit at all ✎): `scry/render.rs` (controls `:305`, summary `:331`, body `:516`, unified `:35`). Controls groups drop by priority: req/resp part, words/bytes, side/unified, decoded/raw, stepper, `→ Comparer`. States `comparing…`, `loading…`/`Loading from history…`, `too large to compare (N MiB)`, `No <part> on side A/B`, `Could not load A/B`, `Identical · the same bytes on both sides`, `binary — showing byte diff`, `raw body — why`. Keys `[scry]` `n`/`N`/`]`/`[` diff, `u` layout, `b` mode, `d` decoded, `tab` part, `c` to Comparer, `esc` close (anchor kept). Hit: Overlay, Backdrop, Button.

## 7. Quick Cast (app-level, every request surface) — `tools/quick_cast*.rs`

| View | Source | Reach | Notes |
|---|---|---|---|
| Quick Cast menu | builder `tools/quick_cast.rs` (`MAX_ROWS` 14, footer `Enter starts at once · scope checked`) | `scan.quick_cast` (unbound; editor menu `Quick Cast…`, Space ▸ Act); insertion dropdown on a point (same builder, `At::Point`) | Rows: `Saved Casts` header + casts, `New Cast from file…`, `New Cast…`, `Ask Apprentice…`, `Checks for <ctx> · N ▸` (or `Any check (no context match)`). Request only; `wrap` cast needs selection |
| Cast form | model `tools/quick_cast_form.rs` (19 fields: Path, Save as, Name, Kind, ranges, Base, Digits, Set, Items, File, Insert, Encoding, Encode, Save); render `ui/cast_form.rs:27` | menu rows | Overlay; field Buttons, `‹ ›` Prev/Next, `+`/remove encode chain, ReleaseButton buttons; `Working…`; modes `Quick Cast from file → …` |
| Ask Apprentice | `tools/quick_cast_ask.rs` | menu row | disabled `the Apprentice is off` / no endpoint; result = Cast card → configurator prefilled; never runs itself |
| Run | via Ritual (`ritual/mod.rs:765-1194`): toast `Quick Cast: <sel> · started · …`; OOS dialog | | |

## 8. Message editor widget — `editor/`

| Item | Source |
|---|---|
| Widget | `editor/mod.rs:292 Editor`; options `:94` (line_numbers on, wrap off, tab, read_only, show_status, mode) |
| Render | `editor/render.rs:163 render` (pure; returns `EditorView`) |
| Input | `editor/handle.rs` actions: Click/DoubleClick (word/token)/TripleClick (line)/Drag/DragEnd, Scroll, Page, Cut/Paste/Undo/Redo/SelectAll/Expand/Shrink selection, Convert ▸, ReplaceSelection, FixContentLength, ToggleWrap/LineNumbers, OpenExternalEditor/ExternalEdited, InsertText/Key |
| Status | `editor/status.rs`: `Ln, Col · a/b B` (`:61`), encoding `JSON · utf-8 · CRLF`, `read-only · …`; under lens → status line (focused editor only), unfocused caveat = `!` on rule |
| Overlays | `OverlayKind` `mod.rs:148`: Insertion, Candidate{hot,marked}, Match, Placeholder{captured}, Custom, Change{kind,current} |
| Highlight | read-time; >256 KiB bodies tokenized off-thread (`editor/job.rs`), region colours until ready; lazy long lines (`layout.rs` LONG_LINE 4096) |
| Hex | `layout.rs:24-30` 16 bytes/row; read-only; for binary/encoded bodies or `ViewMode::Hex` |
| Undo | `editor/history.rs` 1000 records / 32 MiB |
| Keys `[editor]` | `ctrl+x/v/z/y`, `ctrl+shift+↑/↓` expand/shrink, `ctrl+a`, `ctrl+shift+n`/`alt+z` wrap, `ctrl+shift+l`/`alt+l` line numbers, `ctrl+shift+y`/`alt+c` Oracle payload; global `ctrl+c` copy, `ctrl+e` external |
| Menu | `menu.rs:1185 editor_entries`: verbs (Send to Transmuter, Quick Cast…, Selection ▸), Send to Comparer, Cut/Copy/Paste, Select all, Expand selection, Convert selection ▸, Insert Oracle payload ▸ (Payload / as URL), Line wrap ✓, Line numbers ✓ |

States / caveats (`status.rs:324-331`, body view `mod.rs:1420-1466`):
| Condition | Caveat / behaviour |
|---|---|
| Binary body | `Binary body · (read-only) hex view` |
| Content-encoded | `<codings> body · hex view, not decompressed` (decoded only in Render / Scry) |
| Chunked | `Chunked body · framing shown as-is`, no tokens |
| Structured > tokenize limit | `Body over N · not highlighted` |
| UTF-16/32 BOM | `UTF-16/32 body · not highlighted` |
| CT mismatch | `Content-Type says X, body looks like Y` |
| Read-only edit | toast `Read-only message`; hex edit `The hex view is read-only` |
| Fix CL | `Content-Length already matches the body`, `Transfer-Encoding frames the body · unchanged` |
| Convert fail | `Selection does not decode · unchanged` |
| Non-UTF-8 / control / bidi | `\xNN` / `\u{…}` 1:1 glyphs |
| Small pane | status row only when ≥6 rows (`MIN_STATUS_HEIGHT` `mod.rs:144`) |
| PLANNED | find / find next (no action exists; ⚠ `alt+f` conflict in keymap comment) |

## 9. Render view — `render_view/`

| Item | Source |
|---|---|
| State | `render_view/mod.rs` `RenderPane` (hosts: Proxy history response, Recast response, Oracle) ; `RenderCmd` `:61-80` (ShowRaw, ShowRender, Toggle, Cycle, SaveDefault, NextImageBackend, NextImageProtocol, SaveImageDefaults, GoToLink, CopyLink) |
| Draw | `render_view/draw.rs:304 body`, chips `:55` / `:89 chips_on_border` (classic `Raw | Render`), header `:747`, picture `:554`, footer `:480`, selection status `:426` |
| Scroll | hard-coded `render_view/mod.rs:306 scroll_action` |
| Select | `render_view/select.rs` (text output only, `12 ch sel` status) |
| Images | `render_view/image/` builtin kitty/iterm2/sixel/halfblocks + optional `rimage`; `layer.rs` writes escapes after draw |
| Renderers | `hexe-core/src/render/registry.rs:38-90`: image, svg, svg.source, html.chromium (feature), html.text, html.source, pdf.hayro (feature), pdf.pdfium/pdf.mupdf (stubs → "engine not built"), pdf.text, body (`Decoded body`, all categories incl. JSON/Other) |
| Reach | lens: response switch `render`; `render.toggle` `ctrl+shift+e`/`alt+r`; `render.cycle` `alt+n`/`f6`; header renderer name Button cycles; menu |
| Menu | `mod.rs:404-434`: Send to Transmuter, Send to Comparer, Copy, Select all, Go to link [n] target, Copy link [n] target, Show raw, Cycle, Save renderer as default for <cat>, image backend/protocol |

States: Idle `Render unavailable / Waiting for the engine to start` (`draw.rs:329`); Pending `<spin> Rendering with <name>… Ns / Ms` (`:340`); Failed `✗ msg` + `{render.cycle} tries another renderer` + `{render.toggle} shows the raw response` (`:364-380`); Ready text (wrapped, selectable) or pixels (`Scaling the picture…`, `✗ This picture could not be scaled`, `Page cut at N px of M px`, `⚠ no network sandbox (bwrap/unshare not found)` `:592-728`); notes `SVG text isn't drawn (no fonts) · {render.cycle} shows the source` (`:518`), `N requests blocked` (`:505`). Toasts `Only <r> can show <cat> here`, `<r> is the only renderer in this build` (`mod.rs:722,773`). No-graphics terminal → half blocks / pdf.text auto; tmux → half blocks unless `allow_tmux_passthrough`.
Width: reflowing renderers re-ask 300 ms after resize (old layout kept).

## 10. External editor — `external_editor.rs`

`editor.external` `ctrl+e` (Settings: `settings.open_file`). App: `app.rs:5500 open_external`, `:5587 take_external`, `:5595 finish_external`, `:7811 run_external` (✎ audit `:4095/:4190`). Terminal handed over; hexe draws nothing. Outcomes (`external_editor.rs:166-350`): `Applied edit from <editor>…`, `No changes`, `Cannot write the temp file`, `Cannot hand over the terminal`, `Lost track of <editor>`, `Edited file over N MiB · discarded`, `Temp file was deleted · changes discarded`, `Cannot read the edited file`; plus `No message editor focused`, `No external editor configured · see CONFIG.md`. Read-only editors → edit discarded/refused.

## 11. Evidence viewer — `tools/evidence.rs` (NEW, UA2)

`EvidenceView` `:53` read-only viewer over one stored exchange (scan issue probe). Used **only by Scanner** (`tools/scanner/mod.rs`, `render.rs:895`) despite doc mentioning canary hits. Shows requested side, evidence span highlighted + scrolled into view, cap 256 KiB (`VIEW_CAP` `:28`, "past-cap" note); `show :92`, `set_side :133`, `mark_past_view :161`. Send to Recast/Ritual (`SendTo` `:32`; Ritual gets request-side evidence as §); a send before load runs on arrival; `That request is no longer in history` (`:229`).

## 12. Dashboard — `tools/dashboard.rs`

Still **stub** (`:7-27`): panes Tasks (`No tasks yet / Scans, attacks and tool runs report here`) + Event log (welcome text: proxy status, CA URL/path, palette/help keys, Shift-selection tip), `Split::Rows 45/55`, ctx `list`, no keymap context. Reach: Space ▸ App `event log` (AppLens), lens menu `Go to Dashboard` (Place), classic Go `d`. Nothing feeds it. ⚠ It is the only place showing CA file path besides onboarding.

---

## 13. Old audit corrections (✎)

| # | Old claim | Now |
|---|---|---|
| 1 | §5 handler lines `mod.rs:2641/1005/1107`, delete dialogs `:858/:936` | `:2700/:1049/:1152`, dialog `:904` |
| 2 | §5 Traffic exchange response switch `raw  render` | `raw  hex  render` (UA2 EDITOR-03, `peek.rs:146`, `lens_render.rs:3`) |
| 3 | §5 Logger columns `# UTC Tool Method Host URL Status …` | lens uses `LOGGER_SET` `# Tool Method Host Path Status Size …`, UTC is an extra (`lens_list.rs:118`) |
| 4 | §5 Logger has no exchange | it has peek, exchange column, opened exchange (`logger/render.rs:203`) and **Show in Traffic** landing (UA2) |
| 5 | §7 recast lines `2224/2128/2614/1924/979/846/942` | `2318/2222/2789/1991/983/852/948` |
| 6 | §7 "Inspector" naming in CLAUDE.md | UI = **Cast Settings** (user rename) |
| 7 | §8 ritual `mod.rs:2899/2873`, chips list | `3305/3278`; chips add `outliers`; new Diff/Signal/Words/Lines cols; `m/b/o/O` keys; Byte range payloads |
| 8 | §9 transmuter `:953`, comparer `:835` | `:1394`, `:1336`; Comparer gains unified layout + Show in Traffic |
| 9 | Whole audit omits **Scry** overlay (`scry/`), anchor keys `shift+f12`/`ctrl+f12` | built since 11-21 |
| 10 | Whole audit omits Recast **vars not filled** caveats (P0.2), Scry anchor badges | `recast/render.rs:1092-1123,1463` |
| 11 | §0 tools reachable via `tab.select.N` | now driven by tab descriptors; Transmuter/Comparer are places (not bench) |
| 12 | §17 external editor `app.rs:4095/4190` | `app.rs:5500/5595/7811` |
| 13 | §21 Q8 "Recast under 100 columns" | request│response stays side by side down to 80 area cols (stacks <80); Cast Settings under response, deck when slot <13 rows |
| 14 | §20.9 Cauldron | confirmed still no UI |
| 15 | §21 Q4 editor find | confirmed not built |

## 14. Top design issues spotted (for the overhaul)

1. Ritual `Replace N results?` says requests "stay in Proxy › HTTP history" — they are only in Traffic › all (`ritual/mod.rs:793`).
2. Hard-coded keys in copy: `Shift+F11`, `Ctrl+N`, `Ctrl+Shift+V, Shift+Insert` (`cast_settings/render.rs:93`, `cast_settings/mod.rs:965,1164`, `recast/render.rs:1975`) — violates placeholder rule.
3. `ctrl+shift+t` Send to Transmuter is unreachable in Recast (reopen tab), Transmuter, WS message; many ctrl+shift letters mean 2–3 things across Bench.
4. Traffic › sockets and Held ignore width levels (no exchange column at 120/200); Held has no insertion points.
5. Proxy-stopped state not reflected in Traffic/Held empty text (still "Point your browser at …").
6. Logger has no `apprentice` source chip though Apprentice traffic is logged there.
7. `view.brief/raw/hex` have no chords (switch clicks/palette only).
8. Dashboard still a stub but reachable; only static text.
