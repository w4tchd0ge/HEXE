# Group 4 · Traffic (`audit/g04-traffic.md`)

Screens: `traffic-proxy`, `traffic-filter`, `traffic-row-menu`, `dlg-history-delete`, `traffic-exchange`, `traffic-peek`, `view-brief`, `traffic-sockets`,
`proxy-history-classic` (one look). Standard: hyperskills TUI design skill. Captures are `captures/before/<id>/<WxH>__<state>.txt`; code paths are under
`crates/hexe-tui/src/`. Live runs: `a04-ex` (example project) and `a04-hz` (`--temp`, proxy 23150, loopback hostile origin 23151), both stopped.

## Summary

1. The list + exchange layout fits the work (browse rows, keep the selected exchange in view), keeps selection by identity through sort, peek, open and `Esc`, and
   handles every hostile row and body without breaking the frame. The pivot path is short: row → Recast is one key (`Ctrl+R`), cast is the third key; Ritual
   `Alt+I`, finding `Alt+F` are one key; only Comparer needs the menu (about ten arrow presses, twice).
2. What a user cannot see is the main problem: a request in flight has no row; an active status filter has no chip (and at 120 columns the filter slot and
   `clear` vanish too); a failed row says only `ERR`; a `status:404` term gives a silent empty list in `proxy` while it works in `all`.
3. The constant-column fold moves Status, Size, Type, Method and Host out of the table and into the context line whenever the visible rows agree, so the table
   changes shape with every filter and the crumbs push the filter controls off the line.
4. Width handling is uneven: 80 columns shows Type and Time, 200 columns does not; the list stays 62 cells wide at 200 and cuts paths while the exchange has
   120 mostly empty cells.
5. Sockets is the weakest view: `Enter open` opens nothing, no message pane beside the list at 120/200, a stale message stays in the peek under a filter with
   no hits. 21 findings: 0 blocker, 5 major, 12 minor, 4 polish; 15 fix now, 6 owner decision.

## Works well, leave alone

- Selection follows the row, not the index: after `Status▼` the cursor stays on `#6` (`16/20`); after `Enter` / `Esc` and with the peek open the same row is
  selected and visible (`G`, `v` at 80x24 scrolls row 20 to the last list line above the peek). Checked live.
- `v` by width: bottom peek under 100 columns (list keeps 10 rows at 80x24, `v close peek` in the footer), focus list ⇄ exchange from 100; `Tab` goes
  request → response → list; `Esc back`. The peek survives opening and leaving the exchange.
- Hostile content: `traffic-proxy/*hostile-list`, `traffic-exchange/*hostile-*`, `traffic-peek/*hostile-wide`: long path cut with `…` in the row and wrapped in the
  editor, ESC/OSC/C1 as `\x1b…`, `\x9b`, bidi and ZWJ as `\u{…}`, binary body as a hex dump, reason phrase `200 O\x1b[41mK` escaped. No OSC in my `.ansi` files either.
- `Ctrl+R` from a row: stays in Traffic, toast `✓ Sent to Recast #1 · Alt+Shift+R shows it`. Never auto-sends.
- Delete dialog (`dlg-history-delete/*`): exact target `#5 GET /account`, consequence, Cancel default, `Del or Y deletes · Esc keeps it`, fits 80x24.
- Row menu: reasons in the right column (`read-only`, `nothing selected`), `…` on rows that ask, fits 80x24 without paging when opened from the list.
- Header click sorts and a second click reverses with `▲/▼`; a click on a crumb opens `Show column Host` / `Copy 127.0.0.1:9010`; the `proxy` chip opens the
  view menu with its chords; the palette has every column toggle, every filter toggle and `Sort history by #`.
- Double click on a row opens the exchange (live: two clicks in quick succession). This corrects `conventions.md` CONV-22 "a second click does not open": capC's
  second click was only too slow.
- Empty state at `--temp` start names the live listener and the CA URL; the filter no-match state says `/ edit · x clear filters`.
- Filter typing: footer becomes `Enter apply · Esc cancel`, placeholder `url, host or header text`, a 300-character filter scrolls in its slot.

## Findings

### TRAFFIC-01  A request in flight has no row; a hung one appears only after the client gives up
- Severity: major
- Screen: traffic-proxy   Sizes: all
- Evidence: `traffic-proxy/120x40__pending-not-listed.txt` (`0 flows`, `No traffic yet` while `/slow` and `/hang` are in flight). Live (`a04-hz`): 2 s after
  starting `/slow` and `/hang` the list read `… · 200 · text   2` with rows 1–2 only; `/slow` appeared after 6 s as `3 /slow 113 ▎ 6.0 s`; `/hang` appeared as
  `4 /hang ERR` only after curl's 6 s timeout. Rows are written on completion (`tools/proxy/table.rs`, history is the finished-row store; no pending source in
  `lens_list.rs:869`).
- Skill: State and Async Work ("show its result before accepting a conflicting action"); app-patterns › Live Data ("explicit distinction between unavailable and zero"); conventions 1.7 Loading.
- Change: the user sees that something is under way: a request the proxy has forwarded and not yet answered is visible (a row with `…` in Status and a running
  time, or at least a context-line badge `2 in flight`).
- Acceptance: `curl -x <proxy> <origin>/slow &`, capture after 2 s: the list or the context line shows the pending request; after it ends the row reads `200 … 6.0 s`.
- Bucket: needs owner decision. Options: (a) pending rows in the list (`…` status, elapsed time, openable to see the request); (b) a context-line badge
  `N in flight` next to `N new`, no row; (c) leave. Recommend (a); (b) is a cheap interim. Needs an engine event, so not local to this group.
- Files: `tools/proxy/table.rs`, `tools/proxy/lens_list.rs`, `tools/proxy/render.rs` (+ engine notice, shared).
- Verified by: live run

### TRAFFIC-02  An active status filter has no chip; at 120 columns the filter slot and `clear` vanish as well
- Severity: major
- Screen: traffic-filter   Sizes: all
- Evidence: `traffic-filter/80x24__status-4xx-on-no-chip.txt` (new): ` Traffic  proxy · GET · 127.0.0.1:9010  / filter…   static scope clear  4 of 20` (no `4xx`
  anywhere, `grep -c 4xx` = 0). `traffic-filter/120x40__status-4xx-on-no-chip.txt` (new): ` Traffic  proxy · GET · 127.0.0.1:9010     4 of 20 flows │` (no
  filter slot, no chip, no `clear`). `200x60__status-4xx-on-no-chip.txt`: `/ filter…       clear  4 of 20`. Live at 80x24 with 5xx on:
  ` Traffic  proxy · GET · 127.0.0.1:9010 · 500 · 641 B · text  / filter…  1 of 20`. Cause: the four status chips are one group that is dropped whole when the
  line is short; only `static`, `scope`, `params`, `mime` are `.lasting()` (`tools/proxy/render.rs:172-181`).
- Skill: Visual Hierarchy and Accessibility (state needs a label); Responsive Behavior ("preserve state when they reappear"); CONV-23.
- Change: a filter that is on is always named on the context line (`4xx` drawn as an active chip) at every width, and `clear` stays with it; unset status chips
  may still give way.
- Acceptance: palette `Toggle history filter: 4xx responses` at 80x24, 120x40, 200x60: row 1 contains `4xx` and `clear`. Click `4xx` at 80x24: the chip stays, lit.
- Bucket: fix now
- Files: `tools/proxy/render.rs` (mark a set chip lasting; `clear` before crumbs). The give-way order itself is `shell/context_line.rs` (group 1).
- Verified by: live run

### TRAFFIC-03  `status:404` in Traffic › proxy gives a silent empty list
- Severity: major
- Screen: traffic-filter   Sizes: all
- Evidence: live, `/status:404` `Enter` at 80x24: ` Traffic  proxy   / status:404    2xx 3xx 4xx 5xx  static scope clear   0 of 20` / `No matching items` /
  `20 items hidden by the filter` / `/ edit · x clear filters`. The same text in Traffic › all filters by status (`traffic-all/*filter-structured`). The proxy
  filter is a plain substring; terms are read only when `structured` is set, which only the Logger does (`tools/proxy/filter.rs:118-120`). Same lens, same slot,
  same placeholder, two grammars.
- Skill: Input, Focus, and Editing (short footer for available actions; errors need a place); CONV-09 ("an unparsable term says so in the filter slot").
- Change: typing a `host:` / `status:` / `method:` / `source:` term in `proxy` either works as in `all`, or the no-match state says
  `status: terms work in Traffic › all · here use the 4xx chip`.
- Acceptance: `/status:404` `Enter` in `proxy`: rows `9` and `17`, or the named line above; never only `No matching items`.
- Bucket: fix now for the message. Whether `proxy` reads the terms is the owner's (recommend: yes, one grammar per lens).
- Files: `tools/proxy/filter.rs`, `tools/proxy/render.rs:628-632`, `tools/proxy/mod.rs`.
- Verified by: live run

### TRAFFIC-04  A failed row says only `ERR`; the reason needs the peek or the opened exchange, and is cut there
- Severity: major
- Screen: traffic-proxy, traffic-peek   Sizes: all (worst at 80x24)
- Evidence: `traffic-proxy/80x24__refused-origin-list.txt`: `21 GET 127.0.0.1:21210 /ansi ERR` (policy refusal). Live: `4 /hang  ERR` and `5 /reset  ERR`
  look the same (client gave up vs. upstream error); Size, Type, Time empty. `traffic-peek/80x24__a04-err-row-peek.txt` (new):
  ` Request failed: upstream-connect: http://127.0.0.1:23151: could not connect t…` (cut, not wrapped, six empty rows under it). The row already carries the
  reason (`summary_outcome` "from the row alone", `tools/proxy/mod.rs:1945-1955`; `"ERR"` at `lens_list.rs:673`).
- Skill: Visual Hierarchy and Accessibility (status paired with text); conventions 1.7 Errors.
- Change: the selected failed row shows a short cause without opening anything: a word in the row where Size/Type are empty (`ERR refused`, `ERR reset`,
  `ERR connect`, `ERR client gone`), and the peek wraps the full reason.
- Acceptance: request to a non-shop origin in the example project: the row reads `ERR refused` at 80x24; `v`: the peek shows the whole sentence on two lines.
- Bucket: fix now
- Files: `tools/proxy/lens_list.rs`, `tools/peek.rs`, `tools/proxy/mod.rs:1946`.
- Verified by: live run

### TRAFFIC-05  Constant columns leave the table: Status, Size and Type become crumbs and the table changes shape with every filter
- Severity: major
- Screen: traffic-proxy, traffic-filter   Sizes: all
- Evidence: live at 80x24 after the 5xx chip: header `    # Path                                Time`, one row `12 /api/v1/export?fmt=csv&from=2026-01-01   0 ms`,
  status only as the crumb `500` in plain text colour (`.ansi`: `38;2;216;220;227`, not `danger`). Live `a04-hz` at 120x40 with two 200 rows:
  ` Traffic  proxy · GET · 127.0.0.1:23151 · 200 · text   2 │` over `    # Path   Size   Time` (no Status column, no `/ filter…`, no chips). No-match state
  draws all columns again (`traffic-filter/80x24__no-match.txt`: `# Method Host Path Status Size`). `FOLDABLE` includes `Status`, `Length`, `Mime`
  (`tools/proxy/lens_list.rs:140-148`).
- Skill: Choose the Layout from the Work ("stable panel roles"); Visual Hierarchy (status colour and position are lost).
- Change: the columns a tester reads on every row keep their place.
- Acceptance: filter to 5xx: the header still has `Status` and `Size`; the context line still has `/ filter…`, the active chip and `clear`.
- Bucket: needs owner decision (the fold is a designed feature). Options: (a) fold only identity columns (Host, Method, Tool, TLS), never Status / Size / Type;
  (b) keep all folds but never let crumbs displace the filter slot, a set chip or `clear`, and colour the status crumb; (c) leave. Recommend (a) plus the
  second half of (b).
- Files: `tools/proxy/lens_list.rs:140`, `tools/proxy/render.rs:112-116`.
- Verified by: live run

### TRAFFIC-06  Nothing is selected on arrival or after a filter; `Enter open` then does nothing and says nothing
- Severity: minor
- Screen: traffic-proxy, traffic-filter   Sizes: all
- Evidence: `traffic-proxy/80x24__initial-nosel.txt` (`0/20`, footer `Enter open`). Live: `/users` `Enter` → `0/5`, `Enter` → no change, no toast; `Down`
  selects `7`. At 120x40 the exchange column goes blank (`─ Request ───` with no text) while a filter is on (`traffic-filter/120x40__status-4xx-on-no-chip.txt`).
- Skill: Responsive Behavior ("Clamp scrolling after filtering"); Input, Focus, and Editing (every footer hint true); CONV-17 (never silent).
- Change: the list always has a cursor when it has rows: first row on arrival, and when a filter removes the selected row the nearest remaining row.
- Acceptance: start, `Enter`: the exchange of `#1` opens. `/users` `Enter` `Enter`: `#7` opens. Status row never reads `0/N` with N > 0.
- Bucket: fix now
- Files: `tools/proxy/table.rs:1374` (`select_first`), `tools/proxy/mod.rs`.
- Verified by: live run

### TRAFFIC-07  Sockets: `Enter open` opens nothing, no message beside the list on wide screens, a stale message under a filter with no hits
- Severity: minor
- Screen: traffic-sockets   Sizes: all
- Evidence: `traffic-sockets/120x40__enter-pressed.txt` (list unchanged, footer changes to `M-T hex · … ^T intercept`: focus went to a viewer that is not drawn);
  `traffic-sockets/200x60__data.txt` (list uses 70 of 182 cells, no message pane; only `v` shows the message under the list);
  `traffic-sockets/80x24__no-match.txt`: `No matching messages` over `─ Message ─` / ` echo: {"action":"subscribe","channel":"orders"}` with `0/0`.
  Hints at `tools/proxy/websockets.rs:101-113`.
- Skill: Input, Focus, and Editing › Basic navigation; State and Async Work (late or stale content must not stand for the current selection); CONV-05.
- Change: `Enter` on a message opens it (the peek under 100 columns, focus in a message pane beside the list from 100), or the footer stops saying `Enter open`;
  with no row selected the peek says `No message selected`.
- Acceptance: sockets at 120x40, `Enter` on `#4`: `Message #4 ← client · text · 47 B` is on screen and focused. `/zzz` `Enter`: no message text remains.
- Bucket: fix now (footer text and stale peek); a message column beside the list from 100 columns is the same layout rule the proxy view already has.
- Files: `tools/proxy/websockets.rs`.
- Verified by: capture (no WebSocket client was run in my instances)

### TRAFFIC-08  The screen's own navigation keys are not in help
- Severity: minor
- Screen: traffic-proxy, traffic-exchange, traffic-peek, view-brief   Sizes: all
- Evidence: live, `?` on the list: `History table` lists Space menu, Peek, sort, highlight, comment, delete, clear; searching `open` finds only
  `Open Space menu`, `Open command palette`, `Open navigation menu`. `Enter` (open), `Esc` (back), `Tab` (request → response → list), double click, and the brief
  view's `Enter` = raw (`tools/peek.rs:253-260`) are hard-coded or generic and appear in no help group. The group also lists `Fix Content-Length (intercept)` for
  a read-only list.
- Skill: Input, Focus, and Editing ("contextual help view").
- Change: help under "Here" lists `Open the exchange · Enter`, `Back to the list · Esc`, `Next pane · Tab`, `Show raw (brief view) · Enter`, and under
  `History table (mouse)` `Open · double click`.
- Acceptance: `?`, type `open`: a row `Open the exchange … Enter` under `History table`.
- Bucket: fix now
- Files: `tools/proxy/mod.rs` (help rows of the pane specs), `tools/peek.rs`; `help.rs` if static rows live there (group 2).
- Verified by: live run

### TRAFFIC-09  Wider screens show fewer columns and still cut the path
- Severity: minor
- Screen: traffic-proxy   Sizes: 120x40, 200x60
- Evidence: `traffic-proxy/80x24__focus-list.txt`: `# Method Path … Status Size ▇ Type Time`, full path `/api/v1/export?fmt=csv&from=2026-01-01`.
  `traffic-proxy/200x60__focus-list.txt`: `# Method Path Status Size ▇`, `/api/v1/export?fmt=csv&from=2026…`, while the exchange column right of it is 120 cells
  with lines of 75. The list is fixed at 62 cells from 150 columns (`shell/levels.rs:30`). The header menu still ticks `✓ Type  ✓ Time` at 120x40 where neither
  is drawn (live).
- Skill: Responsive Behavior ("Use constraints and content priorities").
- Change: at 200 columns the list shows at least what it shows at 80 (Type, Time, the whole path of ordinary URLs).
- Acceptance: 200x60 example project: row 12 shows `from=2026-01-01` and the header has `Type  Time`.
- Bucket: needs owner decision (layout rule L3). Options: (a) list width grows with the terminal past 150 (for example 40 %), exchange keeps the rest;
  (b) keep 62 and say `no room` beside ticked columns in the header menu; (c) leave, since F8 Resize and dragging exist. Recommend (a); (b) is a fix-now part.
- Files: `shell/levels.rs` (group 1), `tools/proxy/lens_list.rs:372`, `tools/proxy/mod.rs:1715`.
- Verified by: capture + live run (header menu)

### TRAFFIC-10  The header menu is titled `Pivot · request #6` and starts scrolled past seven pivot rows
- Severity: minor
- Screen: traffic-row-menu   Sizes: all
- Evidence: live, right click on the `Status` header at 120x40: `┏ Pivot · request #6 ━━━━━━ ▴ 7 above ┓` / `this host also has 9010 tcp open` / `✓ Sort by Status` /
  `Reverse sort order  Shift+S` / … / `✓ Type` … `Comment`. A column menu is not about request #6. (capC's `header-menu-open` files show a left click, which sorts.)
- Skill: Visual Hierarchy (meaningful labels); CONV-20.
- Change: the header menu has no pivot section and no pivot title; it starts at `Sort by Status`.
- Acceptance: right click on a column header: first row `Sort by <column>`, no `▴ N above`, no `Pivot ·` in the border.
- Bucket: fix now
- Files: `tools/proxy/mod.rs:1715` and `:2442` (`graph_node` should give no node for a header or crumb menu); the prepend is in `app.rs` (shared).
- Verified by: live run

### TRAFFIC-11  A comment is invisible in the list, and at 80 columns anywhere
- Severity: minor
- Screen: traffic-proxy   Sizes: all
- Evidence: `traffic-proxy/80x24__comment-set.txt`: row `▸●  1 GET / 200 914` (the dot is the highlight; nothing marks the comment).
  `traffic-proxy/120x40__comment-set.txt`: the text is only on the exchange line, clipped: `#1 · proxy · 01:05:55 UTC   heck this login redirect:`.
  The `Comment` column is off by default (header menu).
- Skill: Visual Hierarchy and Accessibility (state needs a visible mark).
- Change: a commented row carries a mark in the gutter, and the peek bar shows the comment under 100 columns.
- Acceptance: `c`, `note`, `Enter` at 80x24: row 1 shows the mark; `v`: the peek bar contains `note`.
- Bucket: fix now (the mark's glyph is the owner's look; reuse the gutter cell beside `●`).
- Files: `tools/proxy/lens_list.rs`, `tools/peek.rs:1007`.
- Verified by: capture

### TRAFFIC-12  The error text in the response pane is a raw error chain, wrapped mid-phrase, with no next step
- Severity: minor
- Screen: traffic-exchange   Sizes: all
- Evidence: `traffic-exchange/80x24__error-refused-origin.txt`: `Request failed: refused:` / `http://127.0.0.1:21210: connection` / `refused by policy: 127.0.0.1: the` /
  `example project reaches only the demo` / `shop (unavailable in the example` / `project for anything else)` / `Only the request was recorded`, centred low in
  an empty pane. `80x24__error-reset.txt`: `Request failed: upstream-protocol: … i/o error: Connection reset by peer (os error 104)`.
  Built at `tools/proxy/mod.rs:1948` and `render.rs:1222-1226`. Recast's pane follows the recipe (`Request failed` / reason / `Check the target and send again`).
- Skill: conventions 1.7 Errors; Visual Hierarchy.
- Change: a bold `danger` headline `Request failed`, the cause in plain words on its own line (`The example project only reaches its demo shop`, `The server reset
  the connection`), the raw detail muted below, then `Only the request was recorded · Ctrl+R sends it to Recast`.
- Acceptance: open the refused row at 80x24: line 1 of the block is `Request failed` alone; no line breaks inside `connection refused by policy`.
- Bucket: fix now
- Files: `tools/proxy/mod.rs:1946-1955`, `tools/proxy/render.rs:1222`.
- Verified by: capture

### TRAFFIC-13  Empty states use classic names and one line that cannot apply
- Severity: minor
- Screen: traffic-proxy, traffic-exchange, traffic-sockets   Sizes: all
- Evidence: `traffic-proxy/120x40__hostile-list.txt`: `No request selected` / `Select one in HTTP history`. `traffic-proxy/80x24__empty-temp.txt`: last line
  `Select a row · . pivots to every next action` under `No traffic yet` (there is no row). `traffic-sockets/80x24__empty.txt`: `Shift+F10 menu · intercept
  WebSocket messages` / `Alt+Shift+H HTTP history`; `No message selected / Select one in WebSockets history` (`websockets.rs:87`). No-match:
  `No matching items / 20 items hidden by the filter` while the count says `flows`. Sources: `tools/proxy/mod.rs:126-147`, `websockets.rs:71-76`, `render.rs:630`.
- Skill: Visual Hierarchy (meaningful labels); CONV-09, CONV-10, CONV-12.
- Change: `Select a row in the list`, `Alt+Shift+H shows proxy`, `No matching flows · 20 hidden · / edit · x clear filters`; the pivot line only when rows exist;
  the count reads `20 flows` at every width (120x40 shows a bare `20`).
- Acceptance: `grep -c 'HTTP history\|WebSockets history\|items'` over new Traffic captures in the lens shell = 0.
- Bucket: fix now
- Files: `tools/proxy/mod.rs`, `tools/proxy/websockets.rs`, `tools/proxy/render.rs`.
- Verified by: capture

### TRAFFIC-14  At 80x24 the list footer drops the pivot keys and keeps `^G go to`; the exchange footer never names `Tab`
- Severity: minor
- Screen: traffic-proxy, traffic-exchange   Sizes: 80x24 (Tab: all)
- Evidence: `traffic-proxy/80x24__focus-list.txt`: `Enter open · ^G go to · v peek · ^P palette · Space menu` (no `^R recast`, `. pivot`, `/ filter`; all three
  work, checked live). `traffic-exchange/80x24__data.txt`: `^R recast · Esc back · ^P palette · M-; menu`; at 120x40 `^R recast · ^G go to · F8 mode · M-I ritual ·
  F9 points · Esc back …`. `Tab` (the only way to the response by keyboard) is in no footer. List hints: `tools/peek.rs:177-192`, `:551`.
- Skill: Input, Focus, and Editing ("short footer for currently available actions"); the owner's pivot rule.
- Change: at 80 columns the row's own next steps outrank the global `^G go to`: `Enter open · ^R recast · . pivot · v peek`; the exchange footer includes
  `Tab response` / `Tab request`.
- Acceptance: 80x24 list footer contains `^R recast` and `. pivot`; exchange footer contains `Tab`.
- Bucket: fix now (existing bindings only). The rank of `^G go to` against tool hints is `ui/status_bar.rs` (group 1).
- Files: `tools/peek.rs`, `tools/proxy/mod.rs:2620`.
- Verified by: capture + live run

### TRAFFIC-15  Peek has no click target; the view switches have no key and no footer hint
- Severity: minor
- Screen: traffic-peek, view-brief, traffic-exchange   Sizes: all
- Evidence: under 100 columns a single click selects, a double click opens full screen; nothing opens the peek by mouse (row menu has no `Peek` row,
  `traffic-row-menu/80x24__menu-open.txt`). `brief  raw  hex` and `raw  render` are click or palette only (`View: brief|raw|hex`, no chord,
  keymap.md §6); the 80x24 exchange footer does not mention them, and the tip strip is the only place that explains `brief`. `Alt+Z` (wrap) is named only in that tip.
- Skill: Input, Focus, and Editing › Mouse support; owner's parity rule; CONV-22.
- Change: the row menu gains `Peek` (with `v`) under 100 columns; the exchange's menu lists `View: brief / raw / hex` with the active one ticked. A default chord
  for the views is the owner's.
- Acceptance: right click a row at 80x24 → `Peek  v`; `Alt+M` in the request pane → three `View:` rows, one `✓`.
- Bucket: fix now (menu rows); needs owner decision for a chord.
- Files: `tools/proxy/mod.rs:1660`, `tools/peek.rs`, `tools/brief.rs`.
- Verified by: live run (double click, palette), capture (menus)

### TRAFFIC-16  Marked rows can only be highlighted, copied or deleted
- Severity: minor
- Screen: traffic-row-menu   Sizes: all
- Evidence: `traffic-row-menu/120x40__marked-menu.txt`: `Act on 3 marked` / `Highlight ▸` / `Copy 3 URLs` / `Delete 3 requests… Del`. Comparing two requests, the
  one task that needs exactly two rows, takes `Alt+M`, about ten `Down`, `Enter`, twice, for each row (`Send to Comparer (request)` has no chord,
  `traffic-row-menu/80x24__menu-open.txt`).
- Skill: app-patterns › Compose Only What the Task Needs ("Batch operations with a reviewed target set"); owner's pivot rule.
- Change: with two rows marked the menu offers `Compare the 2 requests` / `Compare the 2 responses`; with any number, `Send N to Recast`.
- Acceptance: mark rows 7 and 15, `Enter`: the menu has `Compare the 2 responses`; choosing it shows Comparer with both loaded.
- Bucket: fix now (menu rows over existing send actions)
- Files: `tools/proxy/mod.rs:936` area (marked menu), `tools/proxy/actions.rs`.
- Verified by: capture

### TRAFFIC-17  At 80x24 the opened exchange is two 39-cell panes with no one-pane form
- Severity: minor
- Screen: traffic-exchange, view-brief   Sizes: 80x24
- Evidence: `view-brief/80x24__exchange-hex.txt`: `  1 00000000  47 45 54 20 2f 20 48 54  ›│` (8 of 16 bytes, no ASCII column; live: `End` scrolls to
  `‹73  69 20 … |GET /›`, so offset, hex and text are never visible together). `traffic-exchange/80x24__hostile-longpath.txt`: both panes filled by one path.
  Every header wraps (`Content-Type: text/html; charset=ut` / `f-8`). The palette has no zoom action (`zoom` → `No matching actions`).
- Skill: Responsive Behavior ("collapsing secondary panels"); app-patterns › Persistent Context ("avoid squeezing … where no value is readable").
- Change: under 100 columns the focused message can take the whole width.
- Acceptance: 80x24, `Enter`, hex view: one line shows offset, 16 bytes and the ASCII column.
- Bucket: needs owner decision. Options: (a) under 100 columns show one message at a time, `Tab` switches, the other is a one-line header; (b) stack request
  over response; (c) keep the split and add a "widen focused pane" action. Recommend (a).
- Files: `tools/proxy/lens_render.rs:17`, `tools/peek.rs:283`.
- Verified by: capture + live run

### TRAFFIC-18  Sizes are written three ways on one screen
- Severity: polish
- Screen: traffic-proxy, traffic-peek, traffic-exchange   Sizes: all
- Evidence: `traffic-proxy/80x24__hostile-list.txt`: Size `25124`, `13536` (bytes, no unit); `traffic-exchange/80x24__hostile-long.txt`: `Response · 24 KiB`;
  `80x24__hostile-wide.txt`: `2 KiB` for 2117 B but `80x24__hostile-longpath.txt`: `2.1 KiB` for 2199 B and `Request · 3 KiB`.
- Skill: app-patterns › Live Data ("stable units"); CONV-13.
- Change: one formatter: `2.1 KiB`, `24.5 KiB`; the Size column either carries the unit or its header says `Bytes`.
- Acceptance: `/wide` row and its pane title show the same figure.
- Bucket: fix now
- Files: `tools/proxy/columns.rs`, `tools/proxy/lens_list.rs`, `tools/peek.rs`.
- Verified by: capture

### TRAFFIC-19  `Response !` has no explanation
- Severity: polish
- Screen: traffic-exchange   Sizes: all
- Evidence: `traffic-exchange/80x24__hostile-binary.txt`: `─ Response ! · 4.1 KiB ── raw  render ─`; nothing on screen, in the footer or in help says what `!`
  flags. Drawn at `tools/mod.rs:2224` (shared file).
- Skill: Visual Hierarchy and Accessibility (symbol paired with a label); CONV-19.
- Change: with that pane focused the status row says what was found (`! binary body`, `! control characters shown as \xNN`).
- Acceptance: open `/ansi`, `Tab`: the last row contains `control characters`.
- Bucket: fix now
- Files: `tools/mod.rs` (shared, coordinator), `tools/proxy/lens_render.rs`.
- Verified by: capture

### TRAFFIC-20  Highlight colour is hue only
- Severity: polish
- Screen: traffic-proxy   Sizes: all
- Evidence: `traffic-proxy/120x40__highlight-colours.txt` shows `●` on four rows that differ only in the `.ansi` colour; under NO_COLOR all dots are equal
  (conventions §2). The minimap has no plain form at all (`lens_list.rs:469-470`, deliberately hidden then).
- Skill: Visual Hierarchy and Accessibility ("Pair status colors with text or shape").
- Bucket: needs owner decision. Options: (a) without colour the gutter shows the colour's initial (`r`, `o`, `y` …); (b) the peek bar / exchange line names
  the colour; (c) leave, highlight is a personal mark. Recommend (b).
- Change / Acceptance: NO_COLOR, `h` twice on a row: some text on screen names the colour.
- Files: `tools/proxy/lens_list.rs`, `tools/peek.rs`.
- Verified by: capture

### TRAFFIC-21  Classic history at 80x24 shows 8 rows and the Path column is 18 cells
- Severity: polish
- Screen: proxy-history-classic   Sizes: 80x24
- Evidence: `proxy-history-classic/80x24__data.txt`: rows 5–12 only, `/search?q=hexe&so…`, `/api/v1/export?fm…`, two tab bars, a filter row and three frames
  take 9 of 24 rows. Its chip row keeps `2xx 3xx 4xx 5xx hide:static params scope mime:all` at every width, which the lens does not (TRAFFIC-02).
- Skill: Responsive Behavior.
- Change: none proposed for a classic-only screen beyond noting it; the lens is the answer to it.
- Acceptance: n/a
- Bucket: needs owner decision (keep classic as is / retire). Recommend: leave.
- Files: `tools/proxy/render.rs:486`.
- Verified by: capture

## Noticed, left alone

- Tip strip on first open of an exchange takes 3 of 24 rows and passes the dismissing key through (`traffic-exchange/80x24__data.txt`; CONV-18, group 17).
- Help header prints the full project path and `Here: global > proxy > history > list` (live; CONV-11, group 2).
- Context line: the `all proxy sockets` switcher collapses to the single chip `proxy` whenever crumbs exist, at 200 columns too (`traffic-proxy/200x60__focus-list.txt`); the chip does open a view menu (group 1).
- Listener failure is a toast only: `✗ Proxy not started: port in use`, while the empty state still says `Point your browser at 127.0.0.1:21220` (`traffic-proxy/80x24__listener-port-in-use.txt`; GLOBAL-05). The empty state could say `Proxy stopped` (my file, `mod.rs:126`), left because the durable-error ruling is pending.
- Emoji-modifier residue in wide rows (GLOBAL-01).
- `Ctrl+P` palette ranking: `peek` lists Transmuter and Ritual rows after the three real hits (group 2).
- `traffic-proxy/80x24__highlight-colours.txt` is a capture of the pivot menu, not of highlights (capture script slip).
- capC "a hung exchange leaves no row": live it does leave `ERR` once the client disconnects.

## Could not verify

- Sockets interactions live (no WebSocket client run; captures only), including the 80x24 message peek (`traffic-sockets/80x24__message-peek.txt` shows no peek although `v` was sent).
- Pane divider drag and F8 Resize in Traffic; the `N new` badge; minimap click; behaviour with thousands of rows.
- NO_COLOR / 16-colour rendering of the active view switch (`brief raw hex`) in this group; relied on conventions §1.2.
- `Ctrl+Shift` chords under tmux.

## Extra captures taken

- `captures/before/traffic-filter/80x24__status-4xx-on-no-chip`, `120x40__status-4xx-on-no-chip`, `200x60__status-4xx-on-no-chip` (`.txt` + `.ansi`)
- `captures/before/traffic-proxy/120x40__a04-err-row-selected`
- `captures/before/traffic-peek/80x24__a04-err-row-peek`
