# Nav report: mouse-only, group B (session msB2, iteration 2)

Sections: Map lens (Target), Findings lens, Signals lens (Oracle, Canary), Jobs lens (tools + scans), Dashboard, Extensions and plugin tabs.
120x40 first, then an 80x24 pass. No key events were sent. No nmap/ffuf/nxc/sslscan/subfinder on PATH, no D-Bus session (no keychain).

Notation: `L` = click the lens chip at col 3 row 0 (`Traffic ▾`, now drawn as a reverse-video chip with `▾`). It opens the ` Go to ` list. `Go X` = click that row (rows at 120x40: Traffic 3, Map 5, Findings 6, Signals 7, Jobs 8, Recast 11, Dashboard 15, Extensions 16, Settings 17, `◇ Hosts seen` 18 once plugins are loaded). Counts are actions from a fresh launch.
Way back is `L` + `Go to Traffic` (2 clicks) from every lens and from the plugin tab, unless noted. Dialogs close with `[ Cancel ]`/`[ Close ]`. Menus close when you click outside them.

## 1. Summary table

| id | reached | actions | discovery | way back | 80x24 ok |
|---|---|---|---|---|---|
| map-lens | yes | 2 | visible hint (lens chip `▾`) | yes, 2 | yes |
| map-surface-tree | yes | 2 | visible hint | yes, 2 | yes |
| map-surface-empty | no | 5 tried | trial-and-error; the filter needs typed text | n/a | n/a (`text-input-required`) |
| map-card-host | yes | 2 | visible | yes, 2 | n/a (peek instead) |
| map-card-service | yes | 3 | visible | yes, 2 | yes (peek, 4) |
| map-card-path | yes | 3 | visible | yes, 2 | yes (peek, 4) |
| map-card-param | yes | 4 | trial-and-error (double-click a card `Params` row) | yes, 2 | **no** (peek rows don't open; `Enter open` opens the exchange instead) |
| map-peek | yes (80x24 only) | 4 | visible hint `v peek` | yes, `v close peek` hint | yes |
| map-urls | yes | 4 | trial-and-error (click `1 found` in the card) | yes, `surface` word (1) | yes (5: node menu → `▾ 4 more` → Show discovered URLs) |
| map-node-menu | yes | 3 | guessed (right-click) | yes | yes (rows below the fold behind `▾ 4 more`) |
| map-run-submenu | yes | 4 | visible (`Run ▸`) | yes | yes |
| map-run-confirm | n/a | – | no tool installed | – | – |
| map-run-info | yes | 5 | visible | yes, `[ Close ]` | yes |
| map-wordlist-picker | n/a | – | ffuf not installed | – | – |
| map-edit-command | n/a | – | no tool installed | – | – |
| map-scan-nmap | yes | 4 | visible (Space menu, new `Map` section) | yes, `[ Cancel ]` | not tried |
| map-rescan-menu | n/a | – | no host scanned before | – | – |
| map-run-on-shown | n/a | – | needs a tool and a typed filter | – | – |
| map-origins-dialog | n/a | – | the example has one origin | – | – |
| map-import-scan | yes | 4 | visible (Space menu `Map` section) | yes, `[ Cancel ]` | yes |
| map-also-scope | n/a | – | no tool installed | – | – |
| map-out-of-scope-confirm | n/a | – | no tool installed | – | – |
| map-cred-picker | n/a | – | nxc not installed, no keychain | – | – |
| map-session-ffuf | n/a | – | ffuf not installed | – | – |
| map-scope | yes | 3 | visible (`scope` word) | yes, 2 | yes |
| map-scope-rule-form | yes | 4 | visible (`Edit`) | yes, `[ Cancel ]` | yes |
| map-scope-import | yes | 4 | visible (`Import…`) | yes, `[ Cancel ]` (path must be typed) | yes |
| map-scope-remove-confirm | yes | 4 | visible (`Remove`) | yes, `[ Cancel ]` | yes |
| map-scope-start-confirm | yes | 8 | trial-and-error | yes, `[ Cancel ]` | not tried |
| map-creds | yes | 3 | visible (`creds`) | yes, 2 | yes |
| map-cred-form | n/a | – | no keychain | – | – |
| map-cred-delete | n/a | – | no keychain, no credential | – | – |
| findings-lens | yes | 2 | visible hint | yes, 2 | yes |
| findings-list | yes | 4 | guessed (right-click empty list → `New finding`) | yes, 2 | yes |
| findings-detail | yes | 4 | visible | yes, 2 | partial (value rows cut off, F-MB2-12) |
| findings-viewer | yes | 5 | visible (`Evidence` row) | yes, 2 | yes, after wheel-scrolling the detail (6) |
| findings-cvss-edit | yes | 5 | trial-and-error (double-click the row label) | yes, 2 | yes |
| findings-status-menu | yes | 5 | trial-and-error (double-click the label, not the values) | yes, click outside | yes |
| findings-duplicates-menu | partial | 8 | trial-and-error; only the pivot menu's Merge/Don't suggest rows | yes | not tried |
| findings-list-menu | yes | 3 | guessed (right-click) | yes | yes (Export/Import behind `▾ 6 more`) |
| findings-header-menu | yes | 5 | guessed (right-click the header) | yes | yes |
| findings-export | yes | 4 | visible (list menu row) | yes, `[ Cancel ]` | yes (6) |
| findings-import | yes | 4 | visible (list menu row) | yes, `[ Cancel ]` (path must be typed) | not tried |
| findings-merge-confirm | yes | 8 | guessed (right-click the `Notice` row) | yes, `[ Cancel ]` | not tried |
| findings-delete-confirm | yes | 6 | visible (list menu row) | yes, `[ Cancel ]` | yes |
| findings-evidence-remove | yes | 7 | guessed (right-click the Evidence row) | yes, `[ Cancel ]` | not tried |
| signals-lens | yes | 2 | visible hint | yes, 2 | yes |
| oracle-off | yes | 2 | visible | yes, 2 | yes |
| oracle-consent | **no** | 8 tried | – | – | `no-mouse-path` |
| oracle-new-client-confirm | n/a | – | Oracle can't be on (config, restart, network) | – | – |
| oracle-interactions | n/a | – | same | – | – |
| oracle-interaction-detail | n/a | – | same | – | – |
| oracle-payloads-field | n/a | – | same | – | – |
| oracle-row-menu | n/a | – | same | – | – |
| canary-workbench | yes | 3 | visible (`canary`) | yes, 2 | yes |
| canary-new | partial | 5 | guessed (right-click) | clicking elsewhere drops it silently | `text-input-required` |
| canary-rename | no | – | needs a canary; making one needs typed text | – | `text-input-required` |
| canary-delete | no | – | same | – | `text-input-required` |
| canary-hit-detail | no | – | needs a canary and a hit | – | `text-input-required` |
| canary-menu | yes | 4 | guessed (right-click) | yes | yes |
| jobs-lens | yes | 2 | visible hint | yes, 2 | yes |
| jobs-tools | yes | 2 | visible | yes, 2 | yes |
| jobs-results | n/a | – | no tools; the example blocks tools | – | – |
| jobs-run-form | yes (own project only) | 5 from `--no-example` | visible (`+ Run a tool`) | yes, `[ Cancel ]` | not tried |
| jobs-run-confirm | n/a | – | no tool installed | – | – |
| jobs-cancel-confirm | n/a | – | no job can run | – | – |
| browser-confirm | **no** | 4 tried | no mouse entry point found | – | – |
| browser-strip | no | – | depends on browser-confirm | – | – |
| browser-refused-hosts | no | – | same | – | – |
| browser-reset-confirm | no | – | no entry point found | – | – |
| scans-tasks | yes | 3 (empty) / 10 (with a task) | empty state names a key (`Reveal points: F9`); the `F9 points` status hint is clickable | yes, 2 | yes |
| scans-issue-detail | yes | 11 | visible | yes, 2 | not tried (the 80x24 run found no issue) |
| scans-task-menu | yes | 11 | guessed (right-click) | yes | yes |
| scans-rerun-form | yes | 12 | visible (task menu row) | yes, `[ Cancel ]` | yes |
| scans-cancel-confirm | no | 3 tried | the scans finish before a click can reach `Cancel scan` | – | – |
| dashboard | yes | 2 | visible (Go to row) | yes, 2 | yes |
| extensions | yes | 2 | visible (Go to row) | yes, 2 | yes |
| extensions-row-menu | yes | 5 | guessed (right-click; plugins loaded through right-click → Load plugins) | yes | yes |
| extensions-operations | yes | 4 | visible (Details `ops ◇ plugin.hexe.demo.rot-n`) | yes, 2 | yes |
| plugin-tab | yes | 6 | visible (`◇ Hosts seen` at the end of Go to) | yes, 2 (the chip has no `▾` here but still opens Go to) | yes |
| plugin-actions-menu | yes | 7 | visible (`[ ⋯ ]`) | yes | yes |
| plugin-row-menu | no | 2 strategies | the pane has 0 rows; a Recast cast did not add a row | – | – |

Counts (82 ids): **yes 49** · **partial 2** (findings-duplicates-menu, canary-new) · **no 11** · **n/a 20**. map-peek counts as yes (it exists only below 100 cols); jobs-run-form counts as yes (reached in a temporary project).

## 2. Path per surface

From `harness log` (session msB2). Coordinates are col,row.

- **map-lens / tree / card-host**: `click 3 0` (lens chip) · `click 10 5` (Go to Map). The chip is a filled accent block with `▾`, so I clicked it first this time.
- **map-card-service**: … · `click 15 3`. **map-card-path**: … · `click 20 5` (`/account`).
- **map-card-param**: … · `click 25 9` (export) · `dclick 70 10` (card `query fmt csv`) → `‹ GET /api/v1/export › fmt   param`. A single `click 70 10` only selects the row. Clicking `?fmt` in the tree only selects the endpoint.
- **map-node-menu**: … · `click 15 3 right` → `┏ 127.0.0.1:9004` with Related/Orchestrate/scope/Run/Copy/… rows.
- **map-run-submenu**: … · `click 20 14` (`Run`) → ffuf rows `not installed`. **map-run-info**: `click 70 14` → `┏ ffuf is not installed`; closed with `click 70 23` (`[ Close ]`).
- **map-urls**: L · Go Map · `click 15 3` · `click 70 12` (`1 found · 1 answered 2xx`) → `━ ▸ Map › 127.0.0.1:9004 › URLs`. Back: `click 9 0` (`surface`).
- **map-scope**: L · Go Map · `click 17 0`. **rule-form**: `click 24 2` (`Edit`); `click 22 2` first landed in the gap between `+ Exclude` and `Edit` and only redrew the list. **remove-confirm**: `click 31 2`. **scope-import**: `click 40 2`.
- **map-scope-start-confirm**: L · Go Map · scope · `click 31 2` Remove · `click 48 22` `[ Remove ]` · `click 9 0` surface · `click 10 2 right` · `click 20 9` Include in scope → `┏ Start the target scope?`.
- **map-creds**: L · Go Map · `click 24 0`.
- **map-import-scan / map-scan-nmap**: L · Go Map · `click 114 39` (`Space menu` hint) · `click 85 38` (`import scan…`) or `click 85 37` (`scan with nmap…`) in the new `Map` block at the bottom-right of the Space menu.
- **map-surface-empty** (failed): with the rule removed I clicked the `in scope` chip. The context line became `clear   1 host`, the card dropped `· in scope`, and the tree stayed full. The filter itself needs typing.
- **map-peek (80x24)**: L · Go Map · `click 15 3` · `click 50 23` (`v peek` hint) → rule `─ 9001 http on 127.0.0.1 ─── service · in scope ─` under the tree. My first click at col 42 hit `Enter open` instead and opened the full card (see F-MB2-05).
- **findings-lens**: L · `click 10 6` → `No findings yet / Right-click a request in any tool / › Create finding (Alt+F) / n starts a blank one`.
- **findings-list / detail (blank)**: … · `click 20 10 right` · `click 30 10` (`New finding`) → `F-1 New finding`, Detail focused, title in edit.
- **findings-status-menu**: `click 76 3` on `Confirmed` did nothing. `click 64 3` (label) selected the row (`Enter menu`). `dclick 64 3` → Draft/Confirmed/… menu at rows 10–16.
- **findings-cvss-edit**: `dclick 64 5` → metric grid, version still v1, severity still `Info`. `click 75 11` set VC=H → `8.7 High`, v2.
- **findings-list-menu**: `click 20 6 right`. **delete-confirm**: row `Delete finding…` (`click 30 13`). **export**: `click 30 25`. **import**: `click 30 26`. **header-menu**: `click 20 5 right` → `Sort by #/Sev/Status/…` (the frame has no title).
- **findings from traffic**: `click 20 20 right` (#19) · `click 30 25` Create finding · `click 30 6 right` (#5) · `click 40 14` Create finding · L · Go Findings → F-2 with `Notice  Possible duplicate of F-1`.
- **findings-viewer**: `click 80 14` (Evidence row) → `Evidence 1 · Request │ Response`. **evidence-remove**: `click 80 14 right` · `click 85 15` (`Remove selected item`).
- **findings-merge-confirm**: `click 64 2 right` (Notice row) → menu with `Merge evidence into F-1… m` · `click 75 15` → `Merge evidence into F-1?`. `dclick 64 2` on the Notice jumps to F-1. I found no duplicates list.
- **signals-lens / oracle-off**: L · `click 10 7`.
- **oracle-consent** (failed): click and right-click on the pane text (`Turn it on in Settings › Oracle`): nothing. L · Go Settings · `click 6 8` (Oracle) · `click 50 6` ×2, `dclick 50 6`, `click 50 6 right`, `click 108 6` on `[none]  interactsh  hexe-oracle`: only focus moves (`Right next · Left prev · Enter values`). The Space menu has no Oracle row.
- **canary-workbench**: L · Go Signals · `click 19 0`. (Clicking `canary` while the Space menu was open only closed the menu.)
- **canary-menu / canary-new**: `click 10 8 right` → `New canary n` · `click 14 8` → bottom-row `New canary label: _`. `click 20 38` dropped it with no message.
- **jobs-lens / jobs-tools**: L · `click 10 8`. In the example, `click 110 1` (`+ Run a tool`) toasts `External tools are unavailable in the example project`.
- **jobs-run-form**: `start --no-example` · `click 30 5` (Temporary project) · `click 70 23` (`[ Keep lens ]`) · L · Go Jobs · `click 110 1` → `┏ Run a tool`, all tools `✗`.
- **browser-*** (failed): Space menu in Jobs (no browser row), palette (opened from the Space menu, wheel-scrolled ~375 rows: no browser launch row), Settings › Browser (Binary/Profile/Refuse out of scope only), Jobs context line (only `+ Run a tool`).
- **scans with a task**: `click 20 7` (#6) · `click 90 2` (request pane) · `wait 6` (the `Recording the example session…` toast hides the hints) · `click 77 39` (`F9 points`) · `move 77 2` (legend `param.value`) · `click 77 2` → `param.value · 11 checks match` · `click 80 15` (`Checks for param.value · 11 ▸`) · `click 30 24` (Reflected input) · L · Go Jobs · `click 14 0` (`scans`). **issue-detail**: `click 80 3`. **task-menu**: `click 20 3 right`. **rerun-form**: `click 30 11` → `┏ Rerun scan … was 6 of 30 requests`.
- **scans-cancel-confirm** (failed): ran `Time-based blind injection` (6 requests) and `[ Run as it was ]` then right-clicked at once with `--idle 50`; both times the menu said `Cancel scan  not running`.
- **dashboard**: L · `click 10 15`. **extensions**: L · `click 10 16`.
- **extensions-row-menu**: … · `click 20 10 right` · `click 25 10` (`Load plugins`) · `click 15 2 right` → Enable/Disable/Reload/Unload.
- **plugin-tab**: … · L · `click 10 18` (`◇ Hosts seen`) → `◇ Hosts seen hexe.demo · 0 hosts, 0 requests`. **plugin-actions-menu**: `click 115 0` (`[ ⋯ ]`). **plugin-row-menu** (failed): right-click #5 · `Send to Recast` · L · Go Recast · `click 4 1` (`[ Cast ]`, `attempts 1 200`) · back to the plugin tab: still 0 rows.
- **80x24 pass**: Map (surface, peek, node menu + `▾ 4 more`, Run submenu, run-info, scope + rule form/remove/import, creds, Space menu → import scan, URLs via the node menu), Findings (create from Traffic, list, detail, viewer after `scroll 60 8 down --count 2`, status menu, CVSS, list menu + `▾ 6 more`, export, delete, header menu), Signals (oracle, canary, canary menu), Jobs (tools, scans; insertion via dclick row #6 → Space menu `scan points` → `click 12 2` → Checks ▸ → check; task menu; rerun form), Dashboard, Extensions (load, row menu), plugin tab, `[ ⋯ ]`.

## 3. Friction log

**F-MB2-01** `hidden-affordance`, `no-mouse-path` (80x24) — Param cards still need a double-click on a card `Params` row. At 80x24 the peek row `Params  query fmt csv +1` does nothing on click or double-click (it only focuses the peek), and the peek's `Enter open` hint opens the exchange, not the param card.
```
19 |  Params    query  fmt   csv  +1
23 | export │ Intercept off         Enter open · Esc back · ^P palette · Space menu
```

**F-MB2-02** `hidden-affordance` — Findings Detail: clicking a value word (`Confirmed` at col 76) does nothing, not even select the row. Only the label column (`Status`, col 64) selects it, and only a double-click there opens the status menu, which then draws at rows 10–16, far from row 3.
```
 3 | … │ Status      [Draft] Confirmed  False positive  Fixed
```

**F-MB2-03** `focus-unclear`, `modal-trap` — `New finding` opens the title in edit mode (cursor visible at the end of `New finding`, status `Enter save · Esc cancel`) with no visible edit frame. In that state, clicks and double-clicks on the Status row were ignored. A click on the Description row left the edit.

**F-MB2-04** `no-mouse-path`, `dead-end` — Oracle still can't be turned on by mouse. The pane text `Turn it on in Settings › Oracle` is not a link. In Settings › Oracle, `[none]  interactsh  hexe-oracle` ignores click, double-click and right-click. Right-click shows `No menu here`.

**F-MB2-05** `mouse-target-too-small`, `inconsistent-binding` — Status-line hints move between states, so the same column does different things. At 80x24 in Map, col 42 is `Enter open` (opens the full card), col 45 is a separator (nothing), and `v peek` is at col 47–52. Once the peek has focus, the same row reads `Enter open · Esc back` at other columns, and `Enter open` there opens the exchange.

**F-MB2-06** `text-input-required` — New canary is still a bottom-row prompt `New canary label: _` with no buttons. A click anywhere drops it silently. Rename, delete, hits and hit detail all wait on that first canary.

**F-MB2-07** `no-mouse-path` — HEXE's browser: no entry found in the Space menu, the palette, Settings › Browser, or the Jobs context line. browser-confirm, the strip, refused hosts and reset were all unreached.

**F-MB2-08** `no-mouse-path` — In the example project `+ Run a tool` only toasts. The empty state says `In your own project n runs one`, which is a key. The run form appears only in a temporary project.

**F-MB2-09** `no-mouse-path` — Toasts are not clickable. `✓ Created F-1 · Alt+Shift+F goes there` ignores a click (col 95). The new finding is only reached through L → Go to Findings.

**F-MB2-10** `mouse-target-too-small` (targets vanish) — `Recording the example session…` replaces the status hints for about 5 s after start (I had to `wait 6` before `F9 points` existed). `Loading plugins…` stays after the plugins have loaded (still shown on the plugin tab at 80x24). `Insertion points apply to a request · focus one` covered the hints in an opened exchange until I waited.

**F-MB2-11** `layout-break` — The Scope view's first draw still has no `Include (1)` heading; it appears after the next click (120x40 and 80x24).
```
 2 | + Include  + Exclude  Edit  Remove  Import…  Export…
 3 |
 4 | ▸ [x] http 127.0.0.1 port 9004
 6 | Exclude (0)
```

**F-MB2-12** `layout-break` — At 80x24 the Findings Detail still cuts choice rows: `Status [Draft] Confirmed` and `Severity None [Info] Low Medium`, with no cue that more values exist. Evidence sits under `↓ 1 more`.

**F-MB2-13** `layout-break` — The Findings row menu starts with `No pivots here` and five blank rows. At 80x24 this pushes `Clear filters`, `Columns and sort…`, `Export findings…`, `Import findings…` behind `▾ 6 more`. The mouse wheel does not scroll a menu; only a click on `▾ N more` does (same on the Map node menu, `▾ 4 more`).
```
 1 |─ Findings · 1 ────┃  No pivots here                                   ┃
 2 | / filter          ┃                                                   ┃
21 |                   ┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━ ▾ 6 more ┛
```

**F-MB2-14** `dead-end` — With no scope rule, the Map card still said `host · in scope`. Clicking the `in scope` chip turned the context line into `clear   1 host`, the card dropped `in scope`, and the tree stayed the same. No empty state appeared, and it was unclear whether a filter was on.

**F-MB2-15** `hidden-affordance` — Insertion points: points show only on hover, in the legend line. After a check starts, the status line stays `INSERTION … Esc leave`. The mouse leaves only by clicking a non-point. At 80x24, `scan points` from the Traffic list toasts `Insertion points apply to a request · focus one`, so you must open the exchange (double-click) first. The opened exchange's status line has no `F9 points` hint, so I used the Space menu.

**F-MB2-16** `hidden-affordance` — No duplicates list. Double-clicking `Notice  Possible duplicate of F-1` jumps to F-1. Merge and `Don't suggest` exist only in the right-click menu on the Notice row.

**F-MB2-17** `focus-unclear` — The scan task menu offers `Cancel scan  not running` and the status line says `Del cancel` while the task is finished (`✓`). A Canaries right-click drops the pane's focus header (`━ ▸ Canaries` → `─ Canaries`) while the menu is open.

**F-MB2-18** `hidden-affordance` — The plugin tab's chip (`◇ Hosts seen`) has no `▾`, unlike every other lens chip, though it still opens the Go to list.

**F-MB2-19** `text-input-required` — The command palette only filters by typing. With the mouse you wheel through hundreds of rows with no position indicator.

## 4. Regressions (compared with `ux-loop/iter-01/parts/nav-report-mouse.B.md`)

Worse:
- findings-status-menu: in iter-01 a single click on the Status row selected it. Now a click on a value word (`Confirmed`) does nothing; only the label column responds (F-MB2-02). Count unchanged (5 vs 6), discovery harder.
- findings-detail after `New finding`: the title edit state swallows clicks on other rows (F-MB2-03). This path did not exist in iter-01 (I created findings from Traffic then).
- findings-list-menu at 80x24: Export/Import sit behind `▾ 6 more` because of the empty `No pivots here` block (F-MB2-13). iter-01 did not try this at 80x24, so it is new information rather than a proven regression.
- No other surface got worse in reach or action count.

Better:
- Every lens (map-lens, findings-lens, signals-lens, jobs-lens): the lens name is now a visibly marked chip `Traffic ▾`. Discovery moved from trial-and-error to visible (F-MB-01 fixed).
- map-import-scan and map-scan-nmap: 5 → 4 actions. The Space menu has a `Map` block with `scan with nmap…`/`import scan…`, so the palette is no longer needed (F-MB-03 fixed).
- map-urls at 80x24: the node menu's `▾ 4 more` brings `Show discovered URLs` into reach with one click, and the click is not refused (F-MB-07 not seen).
- map-card-param: 5 → 4 (the double-click works directly; same mechanism).
- findings-cvss-edit: opening the grid no longer writes a default vector; severity and version stay until a metric is picked (F-MB-09 fixed).
- findings-list/detail: reachable in 4 without Traffic via right-click → `New finding`, which now creates a finding with a placeholder title.
- findings-export/import: 6 → 4 (the list menu offers them on the empty list).
- findings-merge-confirm: reached (8). iter-01 did not record it.
- Opened exchange at 80x24: the context line now has a clickable `‹ back`, and the `Esc back` status hint returns to the tree.
- No change: oracle-consent, canary-*, browser-*, plugin-row-menu, scans-cancel-confirm still unreached; the scope first-draw heading bug and the lingering toasts remain.
