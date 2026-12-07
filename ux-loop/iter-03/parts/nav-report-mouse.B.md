# Nav report: mouse-only, group B (session msB3, iteration 3)

Sections: Map lens (Target), Findings lens, Signals lens (Oracle, Canary), Jobs lens (tools + scans), Dashboard, Extensions and plugin tabs.
120x40 first, then an 80x24 pass. No key events were sent. No nmap/ffuf/nxc/sslscan/subfinder/Chromium on PATH, no D-Bus session (no keychain).

Notation: `L` = click the lens chip (`Traffic ▾`, col 3 row 0). It opens the Go to list. `Go X` = click that row (at 120x40: Traffic 3, Map 5, Findings 6, Signals 7, Jobs 8, Dashboard 15, Extensions 16, Settings 17, `◇ Hosts seen` 18 once plugins are loaded; the same rows at 80x24). Counts are actions from a fresh launch.
Way back is `L` + `Go to Traffic` (2 clicks) from every lens and from the plugin tab. Dialogs close with `[ Cancel ]`/`[ Close ]`. Menus close when you click outside them.
Status-line hints are clickable. I aimed at them using the attribute digest (bold key letters), because the text grid sometimes shows them a column or two off.

## 1. Summary table

| id | reached | actions | discovery | way back | 80x24 ok |
|---|---|---|---|---|---|
| map-lens | yes | 2 | visible hint (lens chip `▾`) | yes, 2 | yes |
| map-surface-tree | yes | 2 | visible | yes, 2 | yes |
| map-surface-empty | no | 4 tried | trial-and-error; the filter needs typed text | n/a | n/a (`text-input-required`) |
| map-card-host | yes | 2 | visible | yes, 2 | n/a (peek instead) |
| map-card-service | yes | 3 | visible | yes, 2 | yes (peek, 4) |
| map-card-path | yes | 3 | visible | yes, 2 | yes (peek) |
| map-card-param | yes | 4 | trial-and-error (double-click a card `Params` row) | yes, 2 | partial: peek → `Enter open` hint opens a cookie param card (5), not the row clicked |
| map-peek | yes (80x24 only) | 4 | visible hint `v peek` | yes, `v close peek` hint | yes |
| map-urls | yes | 4 | trial-and-error (click `1 found` in the card) | yes, `surface` (1) | yes (5: node menu → `▾ 4 more` → Show discovered URLs) |
| map-node-menu | yes | 3 | guessed (right-click) | yes | yes (rows behind `▾ 4 more`) |
| map-run-submenu | yes | 4 | visible (`Run ▸`) | yes | yes |
| map-run-confirm | n/a | – | no tool installed | – | – |
| map-run-info | yes | 5 | visible | yes, `[ Close ]` | yes (also through the nmap form's `[ Review ]`) |
| map-wordlist-picker | n/a | – | ffuf not installed | – | – |
| map-edit-command | n/a | – | no tool installed | – | – |
| map-scan-nmap | yes | 4 | visible (Space menu `Map` block) | yes, `[ Cancel ]` | yes |
| map-rescan-menu | n/a | – | no host scanned before | – | – |
| map-run-on-shown | n/a | – | needs a tool and a typed filter | – | – |
| map-origins-dialog | n/a | – | the example has one origin | – | – |
| map-import-scan | yes | 4 | visible (Space menu `Map` block) | yes, `[ Cancel ]` | yes |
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
| map-cred-form | n/a | – | no keychain (`+ Add` toasts the reason) | – | – |
| map-cred-delete | n/a | – | no keychain, no credential | – | – |
| findings-lens | yes | 2 | visible | yes, 2 | yes |
| findings-list | yes | 3 from Traffic / 4 | visible (toast link `✓ Created F-N`) / guessed (right-click → New finding) | yes, 2 | yes (`n new` hint) |
| findings-detail | yes | 3 / 4 | visible | yes, 2 | partial (choice rows cut off, F-MB3-14) |
| findings-viewer | yes | 4 | visible (Evidence row) | yes, 2 | yes, after wheel-scrolling Detail (6) |
| findings-cvss-edit | yes | 5 | trial-and-error (double-click the label) or click the label + `Enter metrics` hint | yes, 2 | yes |
| findings-status-menu | yes | 5 | trial-and-error (double-click the label) or the label + `Enter menu` hint, or right-click → Set status ▸ | yes, click outside | yes |
| findings-duplicates-menu | partial | 7 | only the Notice row's right-click menu (Merge / Don't suggest) | yes | not tried |
| findings-list-menu | yes | 3 | guessed (right-click) | yes | yes (fits now) |
| findings-header-menu | yes | 5 | guessed (right-click the header) | yes | yes |
| findings-export | yes | 4 | visible (list menu row) | yes, `[ Cancel ]` | yes |
| findings-import | yes | 4 | visible (list menu row) | yes, `[ Cancel ]` | not tried |
| findings-merge-confirm | yes | 7 | guessed (right-click the Notice row) | yes, `[ Cancel ]` | not tried |
| findings-delete-confirm | yes | 6 | visible (list menu row) | yes, `[ Cancel ]` | yes |
| findings-evidence-remove | yes | 6 | guessed (right-click the Evidence row) | yes, `[ Cancel ]` | not tried |
| signals-lens | yes | 2 | visible | yes, 2 | yes |
| oracle-off | yes | 2 | visible | yes, 2 | yes |
| oracle-consent | **no** | 9 tried | – | – | `text-input-required` (server URL) + restart |
| oracle-new-client-confirm | n/a | – | Oracle can't run (config, restart, network) | – | – |
| oracle-interactions | n/a | – | same | – | – |
| oracle-interaction-detail | n/a | – | same | – | – |
| oracle-payloads-field | n/a | – | same | – | – |
| oracle-row-menu | n/a | – | same | – | – |
| canary-workbench | yes | 3 | visible (`canary`) | yes, 2 | yes |
| canary-new | partial | 4 | visible (`n new` hint) | a click elsewhere drops it silently | `text-input-required` |
| canary-rename | no | – | needs a canary; making one needs typed text | – | `text-input-required` |
| canary-delete | no | – | same | – | `text-input-required` |
| canary-hit-detail | no | – | needs a canary and a hit | – | `text-input-required` |
| canary-menu | yes | 4 | guessed (right-click) | yes | yes |
| jobs-lens | yes | 2 | visible | yes, 2 | yes |
| jobs-tools | yes | 2 | visible | yes, 2 | yes |
| jobs-results | n/a | – | no tools; the example blocks tools | – | – |
| jobs-run-form | yes (own project only) | 5 from `--no-example` | visible (`+ Run a tool`) | yes, `[ Cancel ]` | not tried |
| jobs-run-confirm | n/a | – | no tool installed | – | – |
| jobs-cancel-confirm | n/a | – | no job can run | – | – |
| browser-confirm | **no** | 3 strategies | no mouse entry point found | – | `no-mouse-path` |
| browser-strip | no | – | depends on browser-confirm | – | – |
| browser-refused-hosts | no | – | same | – | – |
| browser-reset-confirm | no | – | no entry point found | – | – |
| scans-tasks | yes | 3 (empty) / 10 (+ a wait) with a task | the empty state names a key (`Reveal points: F9`); `F8 mode` hint → Mode menu | yes, 2 | yes (through Space menu `scan points`) |
| scans-issue-detail | yes | 11 | visible | yes, 2 | yes |
| scans-task-menu | yes | 11 | guessed (right-click) | yes | yes |
| scans-rerun-form | yes | 12 | visible (task menu row) | yes, `[ Cancel ]` | yes |
| scans-cancel-confirm | no | 1 try (+3 in iter-02) | scans finish before a click lands | – | – |
| dashboard | yes | 2 | visible (Go to row) | yes, 2 | yes |
| extensions | yes | 2 | visible (Go to row) | yes, 2 | yes |
| extensions-row-menu | yes | 4 | visible `l load` hint, then guessed right-click | yes | yes |
| extensions-operations | yes | 3 | visible (Details `ops ◇ plugin.hexe.demo.rot-n`) | yes, 2 | yes |
| plugin-tab | yes | 5 | visible (`◇ Hosts seen` at the end of Go to) | yes, 2 (the chip has no `▾` but still opens Go to) | yes |
| plugin-actions-menu | yes | 6 | visible (`[ ⋯ ]`) | yes | yes |
| plugin-row-menu | no | 2 strategies | the pane has 0 rows | – | – |

Counts (82 ids): **yes 49** · **partial 2** (findings-duplicates-menu, canary-new) · **no 11** · **n/a 20**. map-peek counts as yes (it exists only below 100 cols); jobs-run-form counts as yes (reached in a temporary project).

## 2. Path per surface

From `harness log` (session msB3, `ux-loop/harness/run/msB3.log`). Coordinates are col,row.

- **map-lens / tree / card-host**: `click 3 0` · `click 10 5`. The tree opens with the host selected and its card on the right (`Facts`, `Services 1`, `Next`, `Imports 1`).
- **map-card-service**: … · `click 10 3`. **map-card-path**: … · `click 12 5` (`/account`) → `GET /account  endpoint · 127.0.0.1:9004 · in scope`.
- **map-card-param**: … · `click 20 9` (export) · `click 30 9` on `?fmt` (only re-selects the endpoint) · `click 70 10` (selects the card row; hint `Enter open`) · `dclick 70 10` → `‹ GET /api/v1/export › fmt   param`.
- **map-node-menu / run-submenu / run-info**: … · `click 15 3 right` · `click 20 14` (`Run ▸` → `ffuf: common paths  not installed`) · `click 70 14` → `┏ ffuf is not installed` · `click 70 23` `[ Close ]`.
- **map-urls**: L · Go Map · `click 10 3` · `click 70 12` (`1 found · 1 answered 2xx`) → `━ ▸ Map › 127.0.0.1:9004 › URLs`. Back: `click 9 0` (`surface`).
- **map-scope**: `click 16 0`. **rule-form**: `click 23 2` (`Edit`) → `┏ Edit include rule`; `click 65 24` Cancel. **remove-confirm**: `click 30 2`. **scope-import**: `click 40 2`.
- **map-scope-start-confirm**: scope · `click 30 2` Remove · `click 48 22` `[ Remove ]` · `click 9 0` surface · `click 10 2 right` · `click 20 9` (Include in scope) → `┏ Start the target scope?`.
- **map-creds**: `click 30 0` (landed on `creds`) → `! Keychain unavailable · no D-Bus session bus`. `click 15 3` (`+ Add`) toasts the reason.
- **map-import-scan / map-scan-nmap**: `click 115 39` (`Space menu` hint) · `click 82 38` (`import scan…`) or `click 82 37` (`scan with nmap…`). My first `click 115 39` opened the ` Go to ` grid instead, because the credentials toast had shifted the hints (F-MB3-06).
- **map-surface-empty** (failed): `click 39 0` on `in scope` → context line `● in scope clear`, tree unchanged; `click 50 0` back. There is no `/ filter…` on the 120-col Map context line.
- **map-peek (80x24)**: L · Go Map · `click 10 3` · `click 38 23` (`v peek`) → rule `─ 9001 http on 127.0.0.1 ─── service · in scope ─`. `click 20 19` (the URLs row in the peek) only focused the peek. `click 34 23` (`Enter open`) opened `‹ 9001 http on 127.0.0.1 › sid … param` (F-MB3-12).
- **findings-lens**: L · `click 10 6`.
- **findings-list / detail (blank)**: `click 20 10 right` · `click 25 10` (`New finding`) → `F-1 New finding`, title in edit (`Enter save · Esc cancel`).
- **findings from Traffic**: `click 20 7 right` · `click 30 14` (Create finding) · `click 55 39` on the underlined toast `✓ Created F-3 · Alt+Shift+F goes there` → Findings with F-3 selected (3 actions).
- **findings-status-menu**: fresh blank finding · `dclick 64 3` → Draft/Confirmed/… menu (5). In another run, `click 64 3` then `dclick 64 3` did nothing (F-MB3-08). `click 26 39` (`Enter menu` hint) opened it. Right-click on the Status row → `Set status ▸` also opens it.
- **findings-cvss-edit**: `dclick 64 5` (fresh) or `click 64 5` + `click 40 39` (`Enter metrics`) → AV/AC/AT… grid.
- **findings-viewer**: from the Traffic path · `click 80 14` (Evidence row) → `Evidence 1 · Request │ Response`.
- **findings-evidence-remove**: `click 80 14 right` · `click 85 15` (`Remove selected item`) → `┏ Remove this evidence?`.
- **findings-merge-confirm**: `click 20 20 right` · Create (#19 → F-1) · `click 20 6 right` · `click 30 14` Create (#5 → F-2, notice `Possible duplicate of F-1`) · toast link · `click 64 2 right` · `click 75 15` (`Merge evidence into F-1…`).
- **findings-duplicates-menu** (partial): `click 64 2` on the Notice → hints `Enter open · m merge · Del dismiss`. The `Enter open` hint jumps to F-1. There is no duplicates list.
- **findings-list-menu**: `click 20 6 right`. **delete**: `click 30 10`. **export**: `click 30 22` (the first click only highlighted the row; after `wait 1` it ran). **import**: `click 30 27` on the empty-list menu. **header-menu**: `click 20 5 right` → `Sort by #/Sev/…` (no title).
- **signals-lens / oracle-off**: L · `click 10 7`.
- **oracle-consent** (failed): `click 36 17` on the `Settings › Oracle` text and `click 20 14 right` (`No menu here`) did nothing. The Space menu (`M-; menu` hint) has no Oracle row. `, settings` · `click 6 8` (Oracle) · `click 50 2`… `click 52 6` on `interactsh` did nothing. `click 70 39` (`Enter values` hint) opened a backend menu, and `click 40 9` chose interactsh → `! interactsh needs a server URL`, `restart to apply`. The URL must be typed. No consent modal appeared.
- **canary-workbench**: L · Go Signals · `click 20 0`. **canary-new**: `click 31 39` (`n new`) → bottom row `New canary label: _`, with no buttons and no hints. `click 15 20` dropped it. **canary-menu**: `click 15 8 right` → `New canary  n`.
- **jobs-lens / tools**: L · `click 10 8`. `click 110 1` (`+ Run a tool`) toasts `External tools are unavailable in the example project`.
- **jobs-run-form**: `start --no-example` · `click 30 5` (Temporary project) · `click 70 23` (`[ Keep lens ]` on the lens-default note) · L · Go Jobs · `click 110 1` → `┏ Run a tool`, all tools `✗`.
- **browser-*** (failed): the Space menu in Jobs has no browser row. Palette from the Space menu (`click 55 34`), then 25 × `scroll 60 12 down --count 15` to the end: no row with "browser". The Jobs context line has only `+ Run a tool`.
- **scans with a task**: `click 20 7` (#6) · `wait 5` (the start toast hides the hints) · `click 78 39` (`F9 points`) → toast `Insertion points apply to a request · focus one` · `click 90 2` (request pane; no F9 hint now) · `click 53 39` (`F8 mode`) · `click 40 14` (`Insertion points`) · `click 77 2` (`hexe`) → `param.value · 11 checks match` · `click 80 15` (`Checks for param.value ▸`) · `click 30 24` (Reflected input) · L · Go Jobs · `click 15 0` (`scans`). **issue-detail**: `click 80 3`. **task-menu**: `click 20 3 right`. **rerun-form**: `click 30 11` → `┏ Rerun scan … was 4 of 40 requests · 1 issue`.
- **scans-cancel-confirm** (failed): `click 50 24 --idle 50` (`[ Run as it was ]`) · `click 20 4 right --idle 50` → `Cancel scan  not running`.
- **dashboard**: L · `click 10 15`. **extensions**: L · `click 10 16`.
- **extensions-row-menu**: … · `click 46 39` (`l load`) → `Extensions (3)` · `click 15 2 right` → Enable/Disable/Reload/Unload.
- **plugin-tab**: … · L · `click 10 18` (`◇ Hosts seen`) → `hexe.demo · 0 hosts, 0 requests`. **plugin-actions-menu**: `click 115 0` (`[ ⋯ ]`).
- **80x24 pass**: Map (surface, peek, param card through the peek, node menu + `▾ 4 more` → URLs, Run submenu, scope + rule form/remove/import, creds, Space menu → import scan, and the nmap form → `[ Review ]` → `nmap is not installed`); Findings (`n new` hint, status menu by double-click, CVSS, list menu incl. Export/Delete, header menu, create from Traffic + toast link, viewer after `scroll 60 8 down --count 2`); Signals (oracle, canary, canary menu); Jobs (tools, scans; insertion by double-clicking row #6 → `M-; menu` hint → `scan points` → `click 19 2` → Checks ▸ → check; issue detail; task menu; rerun form); Dashboard; Extensions (`l load`, row menu); plugin tab and `[ ⋯ ]`.

## 3. Friction log

**F-MB3-01** `no-mouse-path`, `text-input-required` — Oracle still can't be turned on by mouse. The Signals pane text `Turn it on in Settings › Oracle` is not a link. In Settings › Oracle, clicks on the backend values do nothing, but the `Enter values` hint opens a picker where `interactsh` can be chosen. After that, `! interactsh needs a server URL` must be typed and hexe restarted. No consent modal appeared.
```
 6 | ▸ Backend       • none  [interactsh]  hexe-oracle                          restart to apply
 7 |   Server URL    ! unset · no server                                               https://…
 8 |                ! interactsh needs a server URL
```

**F-MB3-02** `text-input-required`, `modal-trap` — `n new` in Canaries is still a bottom-row prompt `New canary label: _`. The status line goes blank (no Enter/Esc hint) and there are no buttons. A click anywhere drops it with no message. Rename, delete, hits and hit detail all depend on making a canary first.

**F-MB3-03** `no-mouse-path` — HEXE's browser. There is no row in the Space menu (Jobs), and none in the palette after wheel-scrolling to its end (~375 rows, no position indicator). browser-confirm, the strip, refused hosts and reset were all unreached.

**F-MB3-04** `inconsistent-binding`, `hidden-affordance` — The Traffic list shows `F9 points`, but clicking it toasts `Insertion points apply to a request · focus one`. Once the request pane has focus, the `F9 points` hint is gone, so I had to use `F8 mode` → `Insertion points`. At 80x24 the opened exchange has no `F8 mode` hint either, so the only route is the Space menu (`scan points`).
```
39 | 6/20 │ Intercept off    Enter open · F8 mode · ^R recast · M-I ritual · F9 points · ^G go to …
39 | 6/20 │ Intercept off              Insertion points apply to a request · focus one · ^G go to …
39 | 6/20 │ Intercept off  1:29            ^R recast · F8 mode · M-I ritual · Esc back · ^G go to …
```

**F-MB3-05** `mouse-target-too-small` (an unintended action) — The `✓ Created F-2 · Alt+Shift+F goes there` toast is now a link, but it expires within seconds, and then the same cells hold other hints. My click aimed at the toast arrived after it had gone, landed on `M-I ritual`, and sent #5 to Ritual (`✓ Sent to Ritual #1`), which I never asked for.
```
39 | 5/20 │ Intercept off                       ✓ Created F-2 · Alt+Shift+F goes there · ^G go to …
39 | 6/20 │ Intercept off    Enter open · F8 mode · ^R recast · M-I ritual · F9 points · ^G go to …
```

**F-MB3-06** `inconsistent-binding` — A toast moves the status hints to other columns and stays after a view change. The credentials error toast from `+ Add` was still showing on the surface view, so my click on the usual `Space menu` cell opened the ` Go to ` grid. The hint for what looks like the same menu reads `Space menu` in some views and `M-; menu` in others (Signals, Settings, Canaries, Scope).

**F-MB3-07** `dead-end` — In the Findings row menu, a click about 250 ms after the menu opened only highlighted `Export findings…` / `Import findings…` (the `▸` moved there). A second click, or the same click after `wait 1`, ran it. A quick click on `Delete finding…` or `Columns and sort…` ran on the first click.

**F-MB3-08** `hidden-affordance` — If I single-click the `Status` (or `CVSS 4.0`) label first and then double-click it, nothing opens; the status line says `Enter menu` / `Enter metrics`. A double-click on a label that isn't selected yet works, and so does a click on the `Enter menu` / `Enter metrics` hint. Value words (`Confirmed`, `Medium`) still never respond to a click.

**F-MB3-09** `focus-unclear` — `New finding` still opens the title in edit mode (cursor, `Enter save · Esc cancel`) with no edit frame. Clicks on Status values are ignored in that state. A click on the Description label leaves the edit.

**F-MB3-10** `no-mouse-path` — In the `┏ Rerun scan` form, `Check ▾`, `Point ▾` and `Recipe ▾` ignore click, double-click and right-click. Only `[ Run ]`, `[ Run as it was ]` and `[ Cancel ]` respond, so "Rerun with changes" can't change anything by mouse.
```
14 | ┃▸ Check            Reflected input ▾                        ┃
15 | ┃  Point            param.value q = hexe ▾                   ┃
16 | ┃  Recipe           none ▾                                   ┃
```

**F-MB3-11** `dead-end` — map-surface-empty. At 120x40 the Map context line has no `/ filter…`; at 80x24 it does. Clicking `in scope` turns it into `● in scope clear` and the tree does not change. No empty state can be reached without typing.

**F-MB3-12** `hidden-affordance` (80x24) — Clicking a row in the Map peek (`URLs  1 found …`) only focuses the peek. The `Enter open` hint then opened the peek's own selected row (`‹ 9001 http on 127.0.0.1 › sid … param`), not the row I clicked.

**F-MB3-13** `layout-break` — The Map node menu still has two blank rows after `→ run a tool on …`. At 80x24 they push `Show discovered URLs`, `Edit`, `Tags…` and `Note…` behind `▾ 4 more`. The wheel does not scroll the menu; only a click on `▾ 4 more` does.

**F-MB3-14** `layout-break` (80x24) — Findings Detail cuts the choice rows off with no cue that more values exist: `Status [Draft] Confirmed`, `Severity None [Info] Low  Medium`.

**F-MB3-15** `dead-end` — scans-cancel-confirm. The example scans finish before a right-click lands. The task menu shows `Cancel scan  not running`, and the status line shows `Del cancel` on a finished (`✓`) task.

**F-MB3-16** `hidden-affordance` — The plugin tab's chip (`◇ Hosts seen`) has no `▾`, unlike every other lens chip, though it opens Go to. `Hosts · 0 rows` stays empty even with 20 flows in history, so plugin-row-menu can't be reached.

**F-MB3-17** `inconsistent-binding` — There are two different "Go to" menus. The lens chip opens a list (`Go to Traffic … Go to Settings`), while the `^G go to` hint opens a grid (`Lenses / Tools and pages / Bench / Learn`). The URL detail offers `[ Show in Site map ]`, but the lens is called Map.

**F-MB3-18** `mouse-target-too-small` — For about 5 s after start, `Temporary · Save project as… keeps it` replaces the status hints, so `F9 points`, `F8 mode` and the others aren't there to click (`wait 5` was needed). At 80x24 the same toast covers part of the Traffic hints.

## 4. Regressions (compared with `ux-loop/iter-02/parts/nav-report-mouse.B.md`)

Worse:
- findings-status-menu / findings-cvss-edit: a double-click right after a single click on the label does nothing (F-MB3-08). A fresh double-click still works and the count is unchanged (5), but the natural "click, then double-click" attempt now fails.
- Toast links (new) bring a new hazard. When a toast expires under the pointer, a click meant for it runs whichever hint took its place; here that sent a request to Ritual (F-MB3-05).
- scans-tasks with a task: the `F9 points` hint in the Traffic list now refuses with a toast, and the request pane has no F9 hint, so the route goes through `F8 mode` → `Insertion points`. The count is the same (10), but there is one more dead end on the way.
- Findings row menu: a quick first click sometimes only highlights the row (F-MB3-07). I did not see this in iter-02.

Better:
- findings-list / findings-detail / findings-viewer: the `✓ Created F-N` toast is now an underlined link. A finding created from Traffic is reached in 3 actions (iter-02: 4 through L → Go Findings; F-MB2-09 fixed).
- findings-list-menu: the five blank rows are gone. At 80x24, Export/Import show without `▾ 6 more` (F-MB2-13 fixed).
- map-scope: the first draw now has the `Include (1)` heading (F-MB2-11 fixed).
- map-card-param at 80x24: was "no", now reachable through the peek and its `Enter open` hint (a cookie param card).
- findings-status-menu / cvss-edit: also reachable by clicking the label and then the `Enter menu` / `Enter metrics` hint shown in the status line (discovery visible instead of trial-and-error).
- extensions-row-menu: 5 → 4, because the `l load` hint is clickable (no more right-click → Load plugins). plugin-tab 6 → 5, plugin-actions-menu 7 → 6.
- canary-new: 5 → 4 through the clickable `n new` hint (still `text-input-required`).
- findings-list at 80x24: the `n new` hint creates a blank finding in one click.
- Settings › Oracle backend: now selectable by mouse through the `Enter values` hint, though Oracle still can't be started (the URL must be typed).
- The 80x24 Map context line shows `/ filter…` (it still needs typing).
- No change: oracle-consent, canary-rename/delete/hit-detail, browser-*, plugin-row-menu, scans-cancel-confirm and map-surface-empty are still unreached. The node menu's blank rows and the 80x24 Findings Detail cut-off remain.
