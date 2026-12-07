# Nav report: mouse-only, group B (session msB, iteration 1)

Sections: Map lens (Target), Findings lens, Signals lens (Oracle, Canary), Jobs lens (tools + scans), Dashboard, Extensions and plugin tabs.
Default size 120x40, 80x24 pass afterwards. No key events were sent. Tools on PATH: only `chromium` (no nmap/ffuf/nxc/sslscan/subfinder). No D-Bus session, so no keychain.

Notation: `L` = click the lens name at col 2 row 0 (opens the ` Go to ` list). `Go X` = click that row. Counts are actions from a fresh launch (Traffic list).
Way back is the same for every surface unless noted: `L` + `Go to Traffic` (2 clicks; works from every lens and from the plugin tab). Dialogs close with their `[ Cancel ]`/`[ Close ]` button. Menus close when you click outside them.

## 1. Summary table

| id | reached | actions | discovery | way back | 80x24 ok |
|---|---|---|---|---|---|
| map-lens | yes | 2 | trial-and-error (lens name does not look clickable) | yes, 2 | yes |
| map-surface-tree | yes | 2 | trial-and-error | yes, 2 | yes |
| map-surface-empty | no | 6 tried | trial-and-error; filter needs text | n/a | n/a (`text-input-required`) |
| map-card-host | yes | 2 | visible | yes, 2 | n/a (no card <100 cols, peek instead) |
| map-card-service | yes | 3 | visible | yes, 2 | yes (as peek, 4) |
| map-card-path | yes | 3 | visible | yes, 2 | yes (as peek, 4) |
| map-card-param | yes | 5 | trial-and-error (double-click on a card row) | yes, 2 | **no** (peek rows don't open) |
| map-peek | yes (80x24 only) | 4 | visible hint `v peek` | yes, 2 | yes |
| map-urls | yes | 4 | trial-and-error (clicked `1 found` in card) | yes, 3 (`surface` word, then L + Go) | yes, via right-click → Show discovered URLs (6; needed 2 clicks, see F-MB-07) |
| map-node-menu | yes | 3 | guessed (right-click) | yes | yes |
| map-run-submenu | yes | 4 | visible (`Run ▸`) | yes | yes |
| map-run-confirm | n/a | – | no tool installed | – | – |
| map-run-info | yes | 5 | visible | yes, `[ Close ]` + 2 | yes |
| map-wordlist-picker | n/a | – | ffuf not installed | – | – |
| map-edit-command | n/a | – | no tool installed | – | – |
| map-scan-nmap | yes | 5 | hidden: Space menu hint → palette → `Target: Scan with nmap…` | yes, `[ Cancel ]` | not tried |
| map-rescan-menu | n/a | – | no host scanned before | – | – |
| map-run-on-shown | n/a | – | needs a tool and a typed filter | – | – |
| map-origins-dialog | n/a | – | the example has one origin | – | – |
| map-import-scan | yes | 5 | hidden: Space menu → palette → `Target: Import scan…` | yes, `[ Cancel ]` | not tried |
| map-also-scope | n/a | – | no tool installed | – | – |
| map-out-of-scope-confirm | n/a | – | no tool installed | – | – |
| map-cred-picker | n/a | – | nxc not installed, no keychain | – | – |
| map-session-ffuf | n/a | – | ffuf not installed | – | – |
| map-scope | yes | 3 | visible (`scope` word on the context line) | yes, 2 | yes |
| map-scope-rule-form | yes | 4 | visible (`Edit`, `+ Include`, `+ Exclude`) | yes, `[ Cancel ]` | yes |
| map-scope-import | yes | 4 | visible (`Import…`) | yes, `[ Cancel ]`; you have to type the path (`text-input-required`) | yes |
| map-scope-remove-confirm | yes | 4 | visible (`Remove`) | yes, `[ Cancel ]` | yes |
| map-scope-start-confirm | yes | 8 | trial-and-error | yes | not tried |
| map-creds | yes | 3 | visible (`creds`) | yes, 2 | yes |
| map-cred-form | n/a | – | no keychain (`+ Add` toasts the reason) | – | – |
| map-cred-delete | n/a | – | no keychain, no credential | – | – |
| findings-lens | yes | 2 | trial-and-error (lens name) | yes, 2 | yes |
| findings-list | yes | 4 | visible (empty state says right-click a request) | yes, 2 | yes |
| findings-detail | yes | 4 | visible | yes, 2 | partial (value rows cut off, F-MB-21) |
| findings-viewer | yes | 5 | visible (`Evidence` row) | yes, 2 | yes, after scrolling the detail (6) |
| findings-cvss-edit | yes | 5 | trial-and-error (double-click) | yes, 2 | not tried |
| findings-status-menu | yes | 6 | trial-and-error (single click only selects the row) | yes, click outside | not tried |
| findings-duplicates-menu | partial | 12 | trial-and-error | yes | not tried |
| findings-list-menu | yes | 5 | guessed (right-click) | yes | not tried |
| findings-header-menu | yes | 5 | guessed (right-click on the header) | yes | not tried |
| findings-export | yes | 6 | visible (list menu row) | yes, `[ Cancel ]` | not tried |
| findings-import | yes | 6 | visible (list menu row) | yes, `[ Cancel ]`; you have to type the path | not tried |
| findings-delete-confirm | yes | 6 | visible (list menu row) | yes, `[ Cancel ]` | not tried |
| findings-evidence-remove | yes | 7 | guessed (right-click the Evidence row) | yes, `[ Cancel ]` | not tried |
| signals-lens | yes | 2 | trial-and-error (lens name) | yes, 2 | yes |
| oracle-off | yes | 2 | visible | yes, 2 | yes |
| oracle-consent | **no** | 9 tried | – | – | – (`no-mouse-path`) |
| oracle-new-client-confirm | n/a | – | Oracle can't be on (needs config, restart and network) | – | – |
| oracle-interactions | n/a | – | same | – | – |
| oracle-interaction-detail | n/a | – | same | – | – |
| oracle-payloads-field | n/a | – | same | – | – |
| oracle-row-menu | n/a | – | same | – | – |
| canary-workbench | yes | 3 | visible (`canary`) | yes, 2 | yes |
| canary-new | partial | 5 | guessed (right-click the list) | yes, clicking elsewhere cancels it silently | not tried (`text-input-required` to finish) |
| canary-rename | no | – | needs a canary, and making one needs typed text | – | `text-input-required` |
| canary-delete | no | – | same | – | `text-input-required` |
| canary-hit-detail | no | – | needs a canary and a hit | – | `text-input-required` |
| canary-menu | yes | 4 | guessed (right-click) | yes | not tried |
| jobs-lens | yes | 2 | trial-and-error (lens name) | yes, 2 | yes |
| jobs-tools | yes | 2 | visible | yes, 2 | yes |
| jobs-results | n/a | – | no finished job (no tools; the example blocks tools) | – | – |
| jobs-run-form | yes (non-example project only) | 5 from `--no-example` | visible (`+ Run a tool` on the rule) | yes, `[ Cancel ]` | not tried |
| jobs-run-confirm | n/a | – | no tool installed | – | – |
| jobs-cancel-confirm | n/a | – | no job can run | – | – |
| browser-confirm | **no** | 6 tried | chromium is installed, but no mouse entry point found | – | – |
| browser-strip | no | – | depends on browser-confirm | – | – |
| browser-refused-hosts | no | – | same | – | – |
| browser-reset-confirm | no | – | no entry point found | – | – |
| scans-tasks | yes | 3 (empty) / 10 (with a task) | empty state says `Reveal points: F9` (key only); the `F9 points` status hint is clickable | yes, 2 | yes |
| scans-issue-detail | yes | 11 | visible | yes, 2 | yes |
| scans-task-menu | yes | 11 | guessed (right-click) | yes | yes |
| scans-rerun-form | yes | 12 | visible (task menu row) | yes, `[ Cancel ]` | yes |
| scans-cancel-confirm | no | – | the 4-request scan finishes before it can be cancelled | – | – |
| dashboard | yes | 2 | visible (Go-to menu row) | yes, 2 | yes |
| extensions | yes | 2 | visible (Go-to menu row) | yes, 2 | yes |
| extensions-row-menu | yes | 5 | guessed (right-click; plugins first loaded with right-click → Load plugins) | yes | not tried |
| extensions-operations | yes | 4 | visible (Details `ops ◇ plugin.hexe.demo.rot-n`) | yes, 2 | yes |
| plugin-tab | yes | 6 | visible (`◇ Hosts seen` at the end of the Go-to menu) | yes, 2 | yes |
| plugin-actions-menu | yes | 7 | visible (`[ ⋯ ]` on the context line) | yes | not tried |
| plugin-row-menu | no | – | the pane has 0 rows: the plugin loads after the example traffic, and the mouse can't make new proxy traffic | – | – |

Counts (81 ids): **yes 48** · **partial 2** (findings-duplicates-menu, canary-new) · **no 11** · **n/a 20**. map-peek counts as yes because it exists only below 100 cols. jobs-run-form counts as yes: reached in a non-example project.

## 2. Path per surface

Taken from `harness log` (session msB). Coordinates are col,row.

- **map-lens / map-surface-tree / map-card-host**: `click 2 0` (lens name → Go-to list) · `click 10 5` (Go to Map). First I clicked the lens name to see whether it was a button. It was the only mouse entry I found: at 120 cols there is no rail and no tab bar.
- **map-card-service**: … · `click 15 3` (service row).
- **map-card-path**: … · `click 20 5` (`/account` row).
- **map-card-param**: … · `click 25 9` (export row; clicking the `?fmt` text only selected the endpoint) · `click 70 10` (card Params row: this only selects it) · `click 70 10 --double` → `‹ GET /api/v1/export › fmt   param`.
- **map-node-menu**: … · `click 15 3 right` → `┏ Pivot · 127.0.0.1:9000`.
- **map-run-submenu**: … · `click 20 12` (Run) → ffuf rows `not installed`.
- **map-run-info**: … · `click 60 12` → `┏ ffuf is not installed`, closed with `click 69 23` `[ Close ]`.
- **map-urls**: L · Go Map · `click 15 3` · `click 70 12` (`1 found · 1 answered 2xx` in the card) → `━ ▸ Map › 127.0.0.1:9000 › URLs`. Back: `click 7 0` (`surface`).
- **map-scope**: L · Go Map · `click 15 0` (`scope 1`).
- **map-scope-rule-form**: … · `click 23 2` (`Edit`) → `┏ Edit include rule`. My first click at col 20 landed between `+ Exclude` and `Edit` and opened `Add exclude rule`.
- **map-scope-remove-confirm**: … · `click 29 2` → `Remove scope rule?`.
- **map-scope-import**: … · `click 38 2` → `┏ Import scope rules`.
- **map-scope-start-confirm**: L · Go Map · scope · `click 29 2` Remove · `click 49 22` [Remove] · `click 7 0` surface · `click 10 2 right` · `click 20 6` Include in scope → `┏ Start the target scope?`.
- **map-creds**: L · Go Map · `click 23 0` (`creds`).
- **map-import-scan**: L · Go Map · `click 114 39` (`Space menu` status hint) · `click 55 35` (`palette` in the Space menu) · `click 30 13` (`Target: Import scan…`). The node menu and the Space menu have no import row.
- **map-scan-nmap**: same path, then `Target: Scan with nmap…` → `Scan with nmap` form, `nmap is not installed · Enter shows how to install it`.
- **map-peek (80x24)**: L · Go Map · `click 15 3` · `click 49 23` (`v peek` hint) → rule `─ 9001 http on 127.0.0.1 ─── service · in scope ─`.
- **map-surface-empty** (failed): the filter needs typed text. I tried node menu → Exclude from scope, then clicking the `in scope` chip. The chip turned into `clear  1 host` and the tree collapsed to the excluded host plus its service. No empty state.
- **findings-lens**: L · `click 10 6` → empty state `No findings yet / Right-click a request in any tool`.
- **findings-list / detail**: L · Go Traffic · `click 20 5 right` (request #4) · `click 30 11` (`Create finding from this`, toast `✓ Created F-1`) · L · Go Findings.
- **findings-viewer**: … · `click 80 13` (Evidence row) → `Evidence 1 · Request │ Response`.
- **findings-evidence-remove**: … · `click 80 13 right` · `click 80 14` (`Remove selected item`) → `Remove this evidence?`.
- **findings-status-menu**: … · `click 64 3` (only selects the row; the hint says `Enter menu`) · `click 64 3 --double` → the Draft/Confirmed/… menu.
- **findings-cvss-edit**: … · `click 64 5 --double` → metric grid `▾ 0.0 None CVSS:4.0/…`.
- **findings-list-menu**: … · `click 20 6 right` → `Pivot · F-1` with New/Set status/Delete/Export/Import.
- **findings-export / import / delete-confirm**: list menu → `Export findings…` (row 21) / `Import findings…` (row 22) / `Delete finding…` (row 10). Clicking `[ Import ]` showed the error variant `Not imported · ~/hexe-findings.json: no such file`.
- **findings-header-menu**: `click 10 5 right` on the header → `Sort by …` rows.
- **findings-duplicates-menu** (partial): created F-2 (#19) and F-3 (#5), both `GET /account`. F-3 shows `Notice  Possible duplicate of F-2`. Double-clicking the notice jumps to F-2. Right-clicking it gives the pivot menu with `Merge evidence into F-2… m` and `Don't suggest F-2 again`. I never saw a separate duplicates list.
- **signals-lens / oracle-off**: L · `click 10 7`.
- **oracle-consent** (failed): clicking `Settings › Oracle` in the pane text does nothing. Right-click on the pane does nothing. L · Go Settings · `click 5 8` Oracle · `click 50 6` on `interactsh` (single, again, double, right) only focuses the field; the hint says `Right next · Enter values`.
- **canary-workbench**: L · Go Signals · `click 18 0` (`canary`).
- **canary-menu / canary-new**: … · `click 10 8 right` → `New canary n` · `click 12 8` → bottom-row prompt `New canary label: _`. It has no buttons, and clicking elsewhere drops it.
- **jobs-lens / jobs-tools**: L · `click 10 8`.
- **jobs-run-form**: in the example project `click 110 1` (`+ Run a tool`) only toasts `External tools are unavailable in the example project`. With `start --no-example`: `click 30 5` (Temporary project) · `click 70 23` (`[ Keep lens ]` on the lens-default note) · L · Go Jobs · `click 110 1` → `┏ Run a tool`, all tools `✗`.
- **scans-tasks with a task**: `click 20 7` (Traffic #6) · `click 90 2` (request pane; clicking `F9 points` before this toasted `Insertion points apply to a request · focus one`) · `click 77 39` (`F9 points`) · `move 77 2` (legend `param.value q=hexe 2/9`) · `click 77 2` → `param.value · 11 checks match` · `click 80 15` (Checks ▸) · `click 30 24` (Reflected input) · L · Go Jobs · `click 13 0` (`scans`) → `scans · 1 task`.
- **scans-issue-detail**: … · `click 80 3`. **scans-task-menu**: `click 20 3 right`. **scans-rerun-form**: menu `Rerun scan with changes…` → `┏ Rerun scan … was 4 of 40 requests`.
- **browser-*** (failed): looked in the Space menu, the palette (Tools group, then wheel-scrolled about 300 rows of the full list: only `Settings: Browser`), Settings › Browser (Binary/Profile/Refuse out of scope, no launch) and Traffic's `proxy` source dropdown (all/proxy/sockets).
- **dashboard**: L · `click 10 15`. **extensions**: L · `click 10 16`.
- **extensions-row-menu**: … · `click 20 10 right` · `click 25 10` (`Load plugins`, 3 plugins) · `click 15 2 right` → Enable/Disable/Reload/Unload.
- **plugin-tab**: … · L · `click 10 18` (`◇ Hosts seen`) → `◇ Hosts seen hexe.demo · 0 hosts`. **plugin-actions-menu**: `click 116 0` (`[ ⋯ ]`).
- **80x24 pass**: replayed Map (surface, peek, node menu, Run submenu, run-info, scope + rule form/remove/import, creds, URLs through the node menu), Findings (list, detail, viewer after `scroll … down`), Signals (oracle, canary), Jobs (tools, scans, insertion → check through the Space menu `scan points`, task menu, rerun form), Dashboard, Extensions, plugin tab. Everything listed was reachable except map-card-param.

## 3. Friction log

**F-MB-01** `hidden-affordance` — The mouse's only way to change lens at 120 cols (no rail) is the lens name on row 0. It looks like a plain title.
```
 0 | Traffic  proxy · 127.0.0.1:9000  / filter…   static  20 │
```
Expected: a visible button or tab. What happened: I found it only by clicking it on a guess.

**F-MB-02** `hidden-affordance`, `no-mouse-path` (80x24) — A Map param card opens only by double-clicking a card `Params` row. A single click selects it and nothing else happens. At 80x24 a click or double-click on peek rows (`Params query fmt csv +1`, `URLs 1 found`) only moves focus to the peek (`Enter open · Esc back`).
Expected: a click opens it. What happened: I needed a double-click at 120 and found no way at all at 80.

**F-MB-03** `hidden-affordance` — `Import scan…` and `Scan with nmap…` are only in the palette. They are not in the node menu or the Space menu.
```
┃  Target: Scan with nmap…      n ┃
┃  Target: Import scan…         i ┃
```
Expected: the rows in the Map node menu. What happened: Space menu → palette was the only mouse path.

**F-MB-04** `inconsistent-binding` — The status line names the Space menu `Space menu` in some views and `M-; menu` in others (Scope, Canaries, Oracle, URLs, opened exchange). Some views have neither, e.g. Signals at 120 while the startup toast shows. Both labels open it when clicked.

**F-MB-05** `mouse-target-too-small` (targets vanish) — Toasts replace the clickable status hints and stay after the view changes. A keychain error from `creds` was still covering the hints in `surface`. `Loading plugins…` stays long after the plugins have loaded. `Recording the example session…` hides the hints at startup.
```
39 | 127.0.0.1 │ Intercept off ! Can't add a credential: no D-Bus session bus · start a keychain…
```

**F-MB-06** `layout-break` — The Scope view's first draw has no `Include (1)` heading: the rule sits on row 4 under a blank row. The heading appears after the next click. This happened at 120x40 and 80x24.
```
 2 |+ Include  + Exclude  Edit  Remove  Import…  Export…
 3 |
 4 |▸ [x] http 127.0.0.1 port 9000
 6 |Exclude (0)
```

**F-MB-07** `mouse-target-too-small` — Node menu rows move after the menu opens (pivot rows such as `Orchestrate` load late). A click aimed at `Exclude from scope` landed on a separator. Another click was refused with `The menu changed · click the row again`.

**F-MB-08** `no-mouse-path` — The toast `✓ Created F-1 · Alt+Shift+F goes there` can't be clicked. The new finding is only reachable by L → Go to Findings.

**F-MB-09** `hidden-affordance` — Double-clicking the `CVSS 4.0 not set · Enter sets one` row opened the editor. It also wrote a default vector straight away: severity went from `Info` to `follows CVSS (None)` and the version from v1 to v2, with nothing chosen.
```
 4 | Severity    follows CVSS (None)
 5 | CVSS 4.0    ▾ 0.0 None CVSS:4.0/AV:N/AC:L/AT:N/PR:N/UI:N/V
```

**F-MB-10** `hidden-affordance` — The Status values (`[Draft] Confirmed False positive Fixed`) look clickable, but a click only selects the row (`Enter menu`). A double-click opens the status menu at rows 10–16, far below the clicked row 3.

**F-MB-11** `hidden-affordance` — Double-clicking `Notice  Possible duplicate of F-2` jumps to F-2. I found no duplicates list. Merging is only in the right-click pivot menu.

**F-MB-12** `no-mouse-path`, `dead-end` — Oracle can't be turned on by mouse. The pane text `Turn it on in Settings › Oracle` isn't a link. In Settings › Oracle the choices `[none]  interactsh  hexe-oracle` ignore click, double-click and right-click (`Right next · Left prev · Enter values`).

**F-MB-13** `text-input-required` — New canary opens a bottom-row prompt `New canary label: _` with no buttons. Clicking anywhere silently cancels it. Rename, delete, hits and hit detail all wait on that first canary.

**F-MB-14** `no-mouse-path` — In the example project, `+ Run a tool` only toasts. The empty state says `In your own project n runs one`, a key. The run form appeared only after I opened a temporary project.

**F-MB-15** `hidden-affordance` — Insertion points: clicking `F9 points` while the list has focus toasts `Insertion points apply to a request · focus one`, so you must click the request pane first. Points show up only on hover, in the legend line. A click on a cell that isn't a point (e.g. the `=` in `q=hexe`) silently leaves the mode. After a check starts the mode stays on (`Esc leave`), and the only mouse exit is clicking a non-point. At 80x24 the opened exchange has no `F9 points` hint, so I used the Space menu → `scan points`.

**F-MB-16** `no-mouse-path` — HEXE's browser: chromium is installed, but no mouse-findable entry exists. I checked the Space menu, the palette's Tools group, Settings › Browser and the Traffic source dropdown. browser-confirm, the strip, refused hosts and reset were all unreached.

**F-MB-17** `text-input-required` — The command palette only filters by typing. With the mouse you wheel through hundreds of rows. It wraps from `Navigation: Confirm` to the top with no position indicator.

**F-MB-18** `focus-unclear` — In a focused Findings Detail or Extensions Details pane, the selected row has no glyph. Only the header `━ ▸` shows pane focus, and the row selection must be colour. A right-click in Canaries dropped the pane's focus header (`─ Canaries ─`) while the menu was open.

**F-MB-19** `dead-end` — With the host excluded, clicking the Map `in scope` chip turned the context line into `clear  1 host`. The tree collapsed but still listed the excluded host. It was unclear whether the filter was on or off, and no empty state appeared.

**F-MB-20** `layout-break` — At 80x24, Findings Detail cuts off its choice rows: `Status [Draft] Confirmed` loses False positive/Fixed/Retest, and `Severity None [Info] Low Medium` loses High/Critical. No horizontal cue shows. Evidence sits below `↓ 1 more`.

**F-MB-21** `hidden-affordance` — The extensions list is empty until `Load plugins` (right-click). After loading, the demo plugin's `Hosts seen` tab shows 0 rows, so plugin-row-menu is unreachable.
