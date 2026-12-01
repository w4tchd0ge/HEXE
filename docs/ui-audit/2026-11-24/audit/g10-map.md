# Group 10: Map: surface, card, menus, URLs, classic views (tag `g10-map`)

Screens: `map-surface`, `map-card`, `map-menu`, `map-urls`, `target-sitemap-classic`, `target-services-classic`, `target-graph-classic`.
Binary `hexe-before`, lens shell, live instance `a10-m` (`--example`, 120x40 and 80x24), captures of capF.
Source paths are relative to `crates/hexe-tui/src/`.

## Summary

1. The tree + card is the right shape for the entity graph (skill: "Navigate a hierarchy", drill-down stack with preview) and its back path works: `Esc` restores the card row, leaving and re-entering the Map restores the tree row.
2. One screen is broken: the discovered-URL table (`map-urls`) takes the keys and draws nothing, at every size; `Ctrl+R` there sends a request to Recast that the user cannot see (reproduced live).
3. Four things on the pivot path are offered and do nothing: the `→ run a tool on …` / `→ <port> tcp open` pivot rows, the `Imports` card row, `s` on a service. All were pressed live.
4. The card hides its own `Next` rows (recast, ritual, Traffic) below a fixed fold with no cue, at 120x40 and worse at 80x24; and the fastest pivot (`Ctrl+R` on a tree row) is shown nowhere on the tree.
5. 14 findings: 1 blocker, 4 major, 6 minor, 3 polish; 12 fix now, 2 owner decision.

Pivot path, counted live in the example project (120x40):

| From | To | Keys | Note |
|---|---|---|---|
| path row (tree) | request in Recast, ready to cast | `Ctrl+R`, `Alt+Shift+R` = 2 | sends the newest exchange of the path; not in the tree footer, Space menu or row menu (MAP-05) |
| path row | same, via the card | `Enter`, move to `recast #N`, `Enter`, `Alt+Shift+R` = 4+ | the row can be below the fold (MAP-04) |
| unseen path (`/backup`) | request in Recast | `Enter`, `Enter`, `Alt+Shift+R` = 3 | works; `Ctrl+R` not tried on it |
| path row | its Traffic rows | `t` = 1 | lands with no row selected (`0/2`); `Esc` does not come back (MAP-10) |
| path row | read-only exchange full screen | `Enter`, `Enter` = 2 | `Esc`, `Esc` returns to the same tree row |
| param (card row) | a request carrying it, in Recast | `Enter` (param card), `Enter` (exchange), `Ctrl+R`, `Alt+Shift+R` = 4 | the param card's `Next` has no recast row |
| service row | its Traffic rows | `t` = 1, or `.`, `Enter` = 2 | |
| service row | a tool run | `r`, `Run ▸` … | the pivot row `→ run a tool on …` does nothing (MAP-02) |
| service row | discovered URLs | not possible | MAP-01 |
| path / host | its findings | not counted | the example project has no finding; by code a `Findings` card row opens the Findings lens (`tools/target/card_ops.rs:248`) |

No step needed copy-paste.

## Works well, leave alone

- Tree keys: `Left` folds, a second `Left` goes to the parent, `Right` unfolds and keeps what was open below; selection survives a filter, a lens switch and `Space m` back.
- `Esc` from a drilled card (`‹ /api/v1 › fmt`) returns to the parent card with the same row selected; from the full-screen exchange back to the card row.
- The card preview follows the selected request row and is labelled with its identity (`─ #18 · proxy · 04:31:54 UTC ─`).
- Empty and no-match states name the next key and the live listener (`No hosts yet / Browse through 127.0.0.1:21511 / or import an nmap scan with i`; `No matching rows / 1 host hidden by the filter / / edit · x clear filters`).
- Unseen paths read as such in three places (`/backup  unseen · ffuf import 200`, the status row `/backup · unseen`, the card's `Source` fact) and the card offers the one sensible action, which works.
- Row menu reasons in the right column (`nothing to undo`, `for a path`, `nothing below`, `broader rule`, `for a scanned service`).
- Hostile paths: percent-encoded, cut with `…`, no escape reaches the terminal (`map-surface/120x40__hostile-paths`).
- The `Status` bar has a text fallback without colour (`5xx`, `tools/target/surface_render.rs:753-761`; code only).
- 80x24: tree alone, `v` peek summarises Next / Requests / Cookies in three lines, `Enter` opens the card over the body, `Esc` returns.

## Findings

### MAP-01  Discovered URLs: the table takes the keys but is never drawn
- Severity: blocker
- Screen: map-urls   Sizes: all
- Evidence: `captures/before/map-urls/120x40__card-row-enter.txt` (capF) and reproduced live (service row, `Enter`, `Enter` on the card's `URLs` row):
  ```
   Map  surface  scope 1  creds   / filter…    in scope  1 │ 9011 http on 127.0.0.1                    service · in scope
  ▸    ▼ 9011 http                          20 ▄▄▄▄▄▄      │─ URLs 1 ────
           /  GET                            1 ▄▄▄▄▄▄      │▸ 1 found · 1 answered 2xx
   9011 http │ Intercept off         ^R recast · ^G go to · F8 mode · / filter · g group · s sort · ^P palette · M-; menu
  ```
  Help in that state says `Here: global > target > services > list > service_urls`. `g`, `s`, `Space`, `Down` change nothing visible. `Ctrl+R` there gave `✓ Sent to Recast #3`, and the bench then held `GET /backup`: a request picked from a list that is not on screen. Same from the row menu (`Show discovered URLs`) and the palette (`map-urls/*__attempt-via-palette`, all three sizes). Cause: `tools/target/surface_ops.rs:49-53` (`surface_on` is false once `services.urls` is set, so keys go to the table) while `tools/target/surface_render.rs:1144-1146` (`shown`) ignores `urls` and keeps drawing the surface. Opened at `tools/target/card_ops.rs:265-268`.
- Skill: Input, Focus, and Editing ("Show a short footer for currently available actions"; visible focus); State and Async Work (render a snapshot of state). CONV-05.
- Change: opening discovered URLs shows the URL table (chips, rows, marks) in place of the tree or the card; `Esc` returns to the service row. Until it is drawn, the row and menu entry are not offered.
- Acceptance: service row, `Enter`, `Enter` on `URLs`: a table with the row `/backup` and the chips `2xx 3xx 401/403 5xx new` is on screen at 80x24, 120x40, 200x60; `Space` shows a mark on the row; `Esc` shows the tree with `9011 http` selected.
- Bucket: fix now
- Files: `tools/target/surface_render.rs`, `tools/target/surface_ops.rs`, `tools/target/url_render.rs`
- Verified by: live run

### MAP-02  Pivot rows that point at a service or host change nothing and say nothing
- Severity: major
- Screen: map-menu (pivot section), map-surface   Sizes: all
- Evidence: live: service row, `.`, `Down` to `→ run a tool on 127.0.0.1:9011`, `Enter`: menu closes, screen and status row unchanged, no toast. Menu as captured live:
  ```
  ┏ Pivot · 127.0.0.1:9011 ━━━━━
  ┃  Related
  ┃▸ → requests to 127.0.0.1:9011
  ┃  Orchestrate
  ┃  → run a tool on 127.0.0.1:9011
  ```
  Host variant: `captures/before/menu-pivot/120x40__host-pivot-menu.txt` then `map-surface/120x40__after-pivot-focus-service.txt` (`→ 9006 tcp open (http)`, nothing happens). The pivot sets `view = Graph` (`tools/target/mod.rs:2374`), which the lens draws as the same surface (`surface_render.rs:1144`).
- Skill: Input, Focus, and Editing › Basic navigation. CONV-05, CONV-17. Owner's rule: pivoting.
- Change: `→ <port> tcp open` selects that service row in the tree (its card shows); `→ run a tool on …` opens that service's `Run ▸` menu. A row that cannot act is not listed.
- Acceptance: host row, `.`, `Enter` on `→ 9011 tcp open (http)`: the tree cursor is on `9011 http` and the card title is `9011 http on 127.0.0.1`. Service row, `.`, `Enter` on `→ run a tool on …`: the Run submenu is open.
- Bucket: fix now
- Files: `tools/target/mod.rs` (FocusService / ShowGraphNode handling under lens), `tools/target/surface_ops.rs`
- Verified by: live run

### MAP-03  `Enter open` on the `Imports` card row does nothing
- Severity: major
- Screen: map-card   Sizes: all
- Evidence: `captures/before/map-card/120x40__a10-import-row-enter-nothing.txt` (host card, `End`, `Enter`):
  ```
  │─ Imports 1 ────
  │▸ example-ffuf.json  Nov 24 04:31 · 1 new service
   127.0.0.1 │ Intercept off   Enter open · ^G go to · F8 mode · Esc back · t traffic · . pivot · ^P palette · Space menu
  ```
  No change, no toast. `tools/target/card_ops.rs:270` (`Act::Import => {}`); the doc comment promises "its command shows under it" (`tools/target/card.rs:160-161`). `Act::Job => run_id("lens.jobs")` (`card_ops.rs:269`) opens the Jobs lens without selecting the job (code only: no job can exist in the example project).
- Skill: Input, Focus, and Editing (footer true in this state). CONV-05.
- Change: `Enter` on an import row unfolds what was imported (file path, command, counts) under the row, or the row is a plain fact line the cursor skips. A job row opens Jobs with that job selected.
- Acceptance: host card, `End`, `Enter`: either a detail line appears under `example-ffuf.json`, or `End` lands on the last actionable row (`these 20 requests in Traffic`).
- Bucket: fix now
- Files: `tools/target/card_ops.rs`, `tools/target/card.rs`
- Verified by: live run (Import); code only (Job)

### MAP-04  The card cuts its sections at a fold and hides the `Next` rows with no cue
- Severity: major
- Screen: map-card   Sizes: 80x24, 120x40 (any card with more lines than the cap)
- Evidence: `captures/before/map-card/80x24__a10-opened-api-v1.txt`:
  ```
  ▸ #18  GET  200    936 B  proxy
  ─ Params 6 ─────────────────────
    body.json.value  name    Ada Demo
  ─ #18 · proxy · 04:31:54 UTC ──────── 936 B · 0 ms   brief  raw ─
  ```
  Five params, both cookies and all four `Next` rows are below the fold. At 120x40 the same card ends on `insertion points on #18 · in Recast` and the rows `recast #18`, `ritual on #18`, `these 9 requests in Traffic` only appear after moving the cursor down (live). The sections get a fixed share and the preview the rest (`tools/target/card_render.rs:61-97`); `draw_lines` stops at the bottom with no marker (`card_render.rs:338-341`).
- Skill: Choose the Layout from the Work (keep the needed data in view); Responsive Behavior. CONV-14.
- Change: a cut card shows `↓ N more` on its last list line (and `↑ N above` when scrolled). The `Next` section, which is the pivot path, is drawn before the long lists or pinned so it is always visible.
- Acceptance: 80x24, `/api/v1`, `Enter`: a line reading `↓ … more` is visible, and `recast #18` is on screen without moving the cursor.
- Bucket: fix now for the cue; needs owner decision for the order. Options: (a) `Next` first, then Requests / Params / Cookies; (b) keep the order, pin `Next` above the preview; (c) cue only. Recommend (b).
- Files: `tools/target/card_render.rs`, `tools/target/card.rs`
- Verified by: live run

### MAP-05  The tree's fastest pivots are not shown on the tree
- Severity: major
- Screen: map-surface, map-menu   Sizes: 80x24, 120x40
- Evidence: `captures/before/map-surface/120x40__data-expanded.txt` last row: `Enter open · ^G go to · F8 mode · a include · e exclude · r run · ^P palette · Space menu`; 80x24: `Enter open · v peek · ^P palette · Space menu`. Live: `Ctrl+R` on the `/api/v1` tree row gives `✓ Sent to Recast #1 · Alt+Shift+R shows it`; `t` and `.` also work there. None of the three is in the footer below 200 columns (200x60 shows `t traffic · . pivot`, never `^R`). The Space menu's `Act on /admin` column has `include`, `exclude`, `run ▸ not here`, `in Traffic` and no Recast row; the path row menu (`map-menu/120x40__path.txt`) and its pivot section (`→ requests under /admin (1)` only) have none either. Hints: `tools/target/surface_ops.rs:1028-1029`, `tools/target/mod.rs:341-387`.
- Skill: Input, Focus, and Editing (footer for the main actions). Owner's rule: few steps to a ready request.
- Change: on a path row with requests the footer leads with the pivots (`^R recast · t traffic · . pivot`) before the scope keys, at 120 and at 80 columns; the path menu and the Space menu's Act column get `Send to Recast` and `Send to Ritual` rows. No new chord.
- Acceptance: 120x40, cursor on `/account`: the last row contains `^R recast`, `t traffic` and `. pivot`. `r` on that row: the menu has a `Send to Recast` row with `Ctrl+R` at the right.
- Bucket: fix now
- Files: `tools/target/mod.rs` (hint tables), `tools/target/surface_ops.rs` (menu, hints), `shell/quick_menu.rs`
- Verified by: live run

### MAP-06  `s` on a service is listed in help and does nothing under the lens
- Severity: minor
- Screen: map-surface   Sizes: all
- Evidence: live help on the tree lists `Show service in site map · s` under `Services`; `s` on `9011 http` changes nothing and gives no toast (status row stays `Enter open · ^G go to · …`). There is no site map to show under the lens.
- Skill: Input, Focus, and Editing (contextual help true for the screen). CONV-17.
- Change: under the lens `s` is not listed for the Map tree, or it says why in a toast.
- Acceptance: Map tree, `?`: no `Show service in site map` row under "Here".
- Bucket: fix now
- Files: `tools/target/surface_ops.rs`, `tools/target/actions.rs`
- Verified by: live run

### MAP-07  Masked values say `click reveals`; the key route is the palette only
- Severity: minor
- Screen: map-card   Sizes: all
- Evidence: `captures/before/map-card/120x40__path-with-requests.txt`: `sid    ••• (9)  in 16 requests on this host  click reveals`. `Enter` on that row drills into the cookie node instead. Live: palette `Target: Reveal a masked value on the Map card` shows `sid    demo-0001` (`…__a10-reveal-via-palette.txt`). `map.reveal_value`, `map.back`, `map.forward`, `map.focus_card` have no chord (keymap.md §6); the note falls back to `click` at `tools/target/card_render.rs:488-490`. The minimap jump (`mouse.map_scroll_to`) has no key; `PgUp/PgDn/Home/End` cover it.
- Skill: Input, Focus, and Editing › Mouse support (match keyboard actions). CONV-22, CONV-10.
- Change: the card's row menu (`Alt+M` on a masked row) has `Reveal value` / `Hide value`, and the note reads `menu reveals` (or the chord once the owner binds one). Forward gets a menu row next to back.
- Acceptance: card focused on `sid`, `Alt+M`: a `Reveal value` row; running it shows `demo-0001`.
- Bucket: fix now (menu rows and wording); the chords are the owner's
- Files: `tools/target/card_render.rs`, `tools/target/card_ops.rs`
- Verified by: live run

### MAP-08  Card rows are not in columns
- Severity: minor
- Screen: map-card   Sizes: all
- Evidence: live, `/api/v1` card:
  ```
  │  #9  GET  404    342 B  proxy
  │  #10  GET  200    936 B  proxy
  │  #16  DELETE  200    363 B  proxy
  │  body.json.value  name    Ada Demo
  │  param.value  fmt     csv
  ```
  Id, method and context label are not padded, so status and size start in a different cell on each row. Row builder `tools/target/card_render.rs:606`.
- Skill: Visual Hierarchy and Accessibility ("stable spacing and labels").
- Change: request rows align id, method, status and size like the Traffic list; param rows pad the context label to the widest one in the section.
- Acceptance: in the capture the `200`/`404` of all request rows start in the same column.
- Bucket: fix now
- Files: `tools/target/card_render.rs`, `tools/target/card.rs`
- Verified by: live run

### MAP-09  Returning from a drilled node restores the row but not the scroll
- Severity: minor
- Screen: map-card   Sizes: 120x40 (seen), likely all
- Evidence: live: `/api/v1` card at the top (first line `─ Requests 9 ─`, `#7`), cursor on `param.value fmt`, `Enter` (param card), `Esc`: the cursor is on `fmt` again but the list now starts at `#9` (header and two rows scrolled off).
- Skill: Choose the Layout from the Work › Navigate a hierarchy ("Back restores selection and scroll position").
- Change: back shows the card exactly as it was left.
- Acceptance: the two captures before `Enter` and after `Esc` are identical.
- Bucket: fix now
- Files: `tools/target/card.rs`, `tools/target/card_ops.rs`
- Verified by: live run

### MAP-10  `t` leaves a filter in Traffic and offers no way back
- Severity: minor
- Screen: map-surface, map-card   Sizes: all
- Evidence: live: `/account`, `t`: ` Traffic  all   / host:127.0.0.1 port:9011 pat…  2 of 20`, status `0/2`, right pane `No request selected`. `Esc` does nothing; `Space m` returns to the Map (row kept). The filter text is cut at 120 columns and stays applied in Traffic's `all` view afterwards.
- Skill: Choose the Layout from the Work › Navigate a hierarchy (back restores); Persistent context.
- Change: after `t` the first matching row is selected so its exchange shows at once, and `Esc` on that list returns to the Map row it came from (the filter is dropped with it).
- Acceptance: `/account`, `t`: status row `1/2` and a request in the right pane; `Esc`: Map with `/account` selected; `Space t`: Traffic unfiltered.
- Bucket: needs owner decision (it changes what `Esc` does on a top-level list). Options: (a) as above; (b) select the first row only, keep `Esc` as is and show a `back to Map` chip in the context line; (c) leave. Recommend (b).
- Files: `tools/target/surface_ops.rs`, `app.rs` (ShowLoggerFilter)
- Verified by: live run

### MAP-11  After an import the host row is folded
- Severity: minor
- Screen: map-surface   Sizes: all
- Evidence: `captures/before/map-surface/120x40__after-import-collapsed-host.txt`: `▸  ▶ localhost  127.0.0.1  22 443 445 2…  13 ▄▄▄▄▄▄` right after `Imported · 4 new services`, where the host was open before. Not reproduced by me (needs a non-example project and a scan file).
- Skill: State and Async Work ("Track selection by stable identity"); Responsive Behavior (preserve state).
- Change: an import keeps the host open and the cursor where it was; new services appear under it.
- Acceptance: temp project, host open, `i`, import an nmap XML: the host row still shows `▼` and its old children.
- Bucket: fix now
- Files: `tools/target/surface.rs`, `tools/target/change.rs`
- Verified by: capture

### MAP-12  Footer hints stay while there is no row
- Severity: polish
- Screen: map-surface   Sizes: all
- Evidence: `captures/before/map-surface/80x24__filter-no-match.txt`: body `No matching rows`, last row ` Map │ Intercept off  Enter open · v peek · a include · ^P palette · Space menu`.
- Skill: Input, Focus, and Editing (footer for currently available actions).
- Change: with no row, the footer shows `/ edit · x clear filters` instead of `Enter open · v peek · a include`.
- Acceptance: filter `nomatchzzz`, `Enter`: the last row has no `Enter open`.
- Bucket: fix now
- Files: `tools/target/surface_ops.rs`
- Verified by: capture

### MAP-13  `Status` bar and scope dot have no legend on the screen
- Severity: polish
- Screen: map-surface   Sizes: all
- Evidence: `captures/before/map-surface/120x40__data-expanded.txt`: every row reads `▄▄▄▄▄▄`; in the `.ansi` the cells are `border` grey for 2xx, blue, amber, red (`tools/target/surface_render.rs:766-775`). Nothing on the screen says the six cells are the share of status classes or that grey means 2xx; `Sev.` is an empty column in a project with no finding.
- Skill: Visual Hierarchy and Accessibility ("Pair status colors with text or shape"); first-time legibility.
- Change: the card's Facts for a node with requests carry the same mix in words (`Status  17 2xx · 1 3xx · 2 4xx · 1 5xx`).
- Acceptance: host card shows a `Status` fact whose numbers add up to the `Req` count.
- Bucket: fix now
- Files: `tools/target/card.rs`
- Verified by: capture (colour), code only (no-colour fallback)

### MAP-14  A cut path row loses its method tag; the cookie count differs between two cards
- Severity: polish
- Screen: map-surface, map-card   Sizes: 120x40, 80x24
- Evidence: `captures/before/map-surface/120x40__hostile-paths.txt`: `/%E6%BC%A2%E5%AD%97/%F0%9F%98%…   1` (no `GET`, while its neighbours show it). Live: the `/account` card says `sid … in 16 requests on this host`, the `sid` card it opens is titled `appeared in 17`.
- Skill: Visual Hierarchy and Accessibility (stable labels); Responsive Behavior (content priorities).
- Change: a long path is cut before the method tag (`/%E6%BC%…  GET`); both cards give the same count, or the row says what it counts.
- Acceptance: the hostile row ends in `…  GET`; `sid` row and `sid` card show one number.
- Bucket: fix now
- Files: `tools/target/surface_render.rs`, `tools/target/card.rs`
- Verified by: capture, live run

### Classic-only views (one look each, 120x40)

- `target-sitemap-classic`, `target-services-classic`: drawn, framed, focus rule heavy; nothing broken in the single capture set. The classic Contents table shows status, length and type per request in aligned columns, which the lens card does not (MAP-08).
- `target-graph-classic` (`…/120x40__data.txt`): `Hosts` is printed twice (`Hosts` then `Hosts (1)`), the count is in parentheses (CONV-12), and the pane is otherwise empty for one host. Polish, classic only; no finding number.
- Under the lens the Graph view is unreachable and its pivots are the cause of MAP-02.

## Noticed, left alone

- Help "Here" on the Map tree is grouped as `Map tree` / `Site map` / `Services` with many shadowed rows (`↳ a (in Site map: Add to scope)`): CONV-11.
- GLOBAL-12 (3000-character path absent): not re-reported; the tree's handling of other long and escaped paths is fine apart from MAP-14.
- `Seen Nov 24 16:00 to Nov 24 01:0x UTC` reversed range, no year (`map-surface/*after-import`): CONV-13.
- Tour box on first visit passes the key through (`map-surface/120x40__tour-box-first-visit`): CONV-18.
- Card `Next` rows use compact chords `^R`, `M-I` in the body: CONV-01.
- Row menu opened with `r` has no title; the `.` variant is `Pivot · /admin`: CONV-20.
- At 80x24 the opened card's status row reads ` Map │` instead of the node label that the tree shows.
- Example Traffic right pane after `t`: `Select one in Logger` (classic name), group 5.

## Could not verify

- Findings from a node (no finding in the example project), the `Sev.` column and minimap ticks with data, `Act::Job`.
- NO_COLOR / 16-colour rendering of the Map (no capture; conventions §1.2 and the code path only).
- Loading, error and `Map full` states (not reachable on localhost).
- MAP-11 live.
- Mouse: card row double-click and minimap click were not exercised (one tree click worked).
- Tooling note: the shared scratchpad had my helper script overwritten by another agent mid-run; a stretch of "dead keyboard" observations came from that and was discarded. Everything above was re-run with a private helper.

## Extra captures taken

- `captures/before/map-urls/120x40__a10-keyed-not-drawn.{txt,ansi}`: **misnamed, do not use as evidence**: taken after the table had been left again; it shows the normal card footer. The capF files `map-urls/*__card-row-enter` and `*__attempt-via-palette` show the broken state.
- `captures/before/map-urls/120x40__a10-blind-ctrl-r-sent.{txt,ansi}`: `Sent to Recast #4` toast, taken from the card (not the URL table); shows only that `Ctrl+R` works from a service card.
- `captures/before/map-card/120x40__a10-import-row-enter-nothing.{txt,ansi}`
- `captures/before/map-card/120x40__a10-reveal-via-palette.{txt,ansi}`
- `captures/before/map-card/80x24__a10-opened-api-v1.{txt,ansi}`
