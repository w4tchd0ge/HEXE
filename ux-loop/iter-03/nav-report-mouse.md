# Navigation report — mouse only — iter-03

Merged from three testers (groups A/B/C), each a fresh agent on its own harness session. Parts kept in `parts/`.

---

## Group A

## Navigation report: mouse only, group A (session msA3, iteration 3)

I sent no key events. Requests from outside the app were used only to set up preconditions; `+ext` marks those paths. They were curl through the proxy on 127.0.0.1:8080, and a local `python -m http.server` serving a 1.1 MiB text file and a corrupt PNG.
In the example project the proxy refuses upstreams other than the demo shop (`Request failed: refused: http://127.0.0.1:9472`), so I used a temporary project (`--first-run --no-example`) for the truncated body and the failed render.
Action counts are mouse events (click, dclick, drag, scroll) from a fresh launch at 120x40, unless a note says otherwise.

### 1. Summary table

| id | reached | actions | discovery | way back (actions) | 80x24 ok |
|---|---|---|---|---|---|
| context-line | yes | 0 | visible | n/a | yes (`/ filter…` + chips `2xx 3xx 4xx 5xx static scope`) |
| status-line | yes | 0 | visible | n/a | yes, but hints move when the start toast ends (F-MA-02) |
| rail | yes (160 cols) | 0 | visible | n/a | — |
| rail-bench | yes (160 cols) | 0 | visible | n/a | — |
| toast | yes | 3 (Space, `copy as…`, `Copy as curl command`) | Space menu | auto | yes |
| too-small | yes | 1 (resize 50x14) | n/a | resize | n/a |
| lens-default-note | yes (`--no-example` only) | 1 + about 5 s wait (`Temporary project`) | visible | yes, 1 (`[ Keep lens ]`) | not tried |
| startup-open-project | yes | 0 | visible | – | yes |
| walkthrough-authorized | yes | 1 | visible | continues | yes |
| terminal-choice | yes | 2 | visible | continues | yes (`HEXE could not tell…`, `Other (best guess)`) |
| colours-choice | yes | 3 | visible | continues | yes |
| tutorial-question | yes | 4 | visible | continues | yes |
| walkthrough-certificate | yes | 6 | visible | continues | yes |
| walkthrough-proxy | yes | 7 | visible | continues | yes |
| walkthrough-check | yes | 8 | visible | yes, 1 (`[ Done ]`) | yes |
| command-palette | yes | 1 (`^P palette`) | visible hint | yes, 1 (outside) | yes |
| help-overlay | yes | 2 (Space, `? keys`) | Space menu | yes, 1 (`Esc close` on the frame) | yes |
| go-menu | yes | 1 (`^G go to`) | visible hint | yes, 1 (`Esc close` hint) | yes (hint at c46 once the toast ends) |
| mode-menu | yes | 1 (`F8 mode`, only after the start toast) | visible hint | yes, 1 | yes, 2 (Space › `modes…`) |
| space-menu | yes | 1 | visible hint | yes, 1 (outside; the start toast hides `Esc close`) | yes |
| space-menu-act-marked | yes | 5 (F8, Mark rows, 2 rows, `M-; menu`) | visible hints | yes, 2 | yes, 6 |
| go-to-id-prompt | yes (text-input-required to use) | 2 (Space, `go to id…`) | Space menu | yes, 1 (`Esc cancel`) | not tried |
| quit-dialog | yes | 2 (Space, `quit`) | Space menu | yes, 1 (`[ Cancel ]`) | yes |
| context-menu-editor | yes | 2 (drag, right-click) | trial-and-error | yes, 1 | not tried |
| context-menu-convert-sub | yes | 6 +ext (`^G`, Held, `[ Intercept is off ]`, drag, right-click, `Convert selection`) | context menu | yes, 1 | not tried |
| pivot-menu-section | yes | 1 (right-click row) | trial-and-error | yes, 1 | yes |
| pivot-popup | yes | 1 (right-click) or 2 (Space, `. pivot`) | Space menu | yes, 1 | yes |
| copy-as-menu | yes | 2 (Space, `copy as…`) | Space menu | yes, 1 | not tried |
| recipe-apply-menu | yes | 4 (drag, right-click, `Selection ▸`, `Transmute with recipe…`) | context menu | yes, 1 | not tried |
| recipe-preview | yes | 5 | context menu | yes, 1 (`[ Close ]`) | not tried |
| pipe-to-shell-prompt | yes (text-input-required) | 4 | context menu | yes, 1 (`Esc cancel`) | not tried |
| variables-view | yes | 2 (Space, `variables…`) | Space menu | yes, 1 (`[ Close ]`) | not tried |
| set-variable-prompt | yes (text-input-required) | 4 | context menu | yes, 1 | not tried |
| hooks-menu | yes | 2 (Space, `hooks…`) | Space menu | yes, 1 (outside) | not tried |
| entity-tags-dialog | yes (text-input-required to add) | 3 (`^G`, Map, `Tags` in the card) | visible card row | yes, 1 (`[ Done ]`; `Esc close` hint does nothing) | not tried |
| entity-note-dialog | yes (text-input-required) | 3 (`^G`, Map, `Note` in the card) | visible card row | yes, 1 | not tried |
| scry-side-by-side | yes | 4 (Space, `mark response as A`, row, `^F12 compare`) | Space menu | yes, 1 | not tried |
| scry-unified | yes | 5 | visible toggle | yes, 1 | not tried |
| scry-identical | yes | 6 | Space menu | yes, 1 | not tried |
| project-picker-open | yes | **1 at ≥150 cols** (`◆ example :9000` chip); about 333 at 120 (`^P`, about 330 notches, click) | visible chip (160) / palette (120) | yes, 1 (`Esc close`) | no chip at 80 |
| project-picker-new | no (text-input-required) | – | `New project… creates one` does nothing on click | – | – |
| project-save-as | partial (text-input-required) | about 333 in a temporary project (palette) | palette only | yes, 1 | not tried |
| project-switch-confirm | no (text-input-required) | – | – | – | – |
| close-example-confirm | yes | 2 (`^G`, `y Close example project`) | Go menu | yes, 1 (`[ Cancel ]`) | not tried |
| traffic-lens | yes | 0 | visible | – | yes |
| traffic-proxy-list | yes | 0 | visible | – | yes |
| traffic-all-list | yes | 2 (`proxy ▾`, `all`) | visible `▾` | yes, 2 | not tried |
| traffic-sockets-list | partial (empty state only) | 2 | visible `▾` | yes, 1 (`proxy`) | not tried |
| traffic-socket-message | n/a | – | no WebSocket traffic | – | – |
| traffic-filter-field | yes (text-input-required to use) | 1 (`/`) | visible | yes, 1 (`Esc cancel`) | not tried |
| traffic-chip-filters | yes | 1 (`5xx`) | visible chip | yes, 1 (`clear`) | yes |
| traffic-body-search | yes (text-input-required) | 2 (Space, `; search bodies`) | Space menu | yes, 1 | not tried |
| traffic-peek | **no** | – | 80x24: no `v peek` hint, no peek row in Space/row menu, none found in 150+ palette notches | – | **no** |
| traffic-exchange-preview | yes (≥100 cols) | 0 | visible | – | n/a |
| traffic-exchange-open | yes | 1 (dclick row) | guessed | yes, 1 (`‹ back`) | yes |
| traffic-row-menu | yes | 1 (right-click) | guessed | yes, 1 | yes (`▾ 4 more` hides Comment/Delete/Columns; one more click) |
| traffic-header-menu | yes | 1 (right-click header) | trial-and-error | yes, 1 | yes (same `Status` mis-hit) |
| traffic-crumb-menu | **no** | – | no crumb at 120/80; at 160 the `:9000` crumb opens Open project | – | – |
| traffic-delete-confirm | yes | 2 (right-click, `Delete…`) | context menu | yes, 1 (`[ Cancel ]`) | not tried |
| traffic-comment-edit | yes (text-input-required) | 2 (right-click, `Comment…`) | context menu | yes, 1 (`Esc cancel`) | not tried |
| traffic-mark-rows | yes | 2 (`F8`, `Mark rows`) | visible hint | yes, 1 (`Esc leave`) | yes, 3 (Space › `modes…`) |
| logger-clear-confirm | yes | 4 | context menu | yes, 1 (`[ Cancel ]`) | not tried |
| logger-paused | yes | 4 +ext (`proxy ▾`, `all`, right-click, `Pause logging`, curl) | context menu | yes, 1 (click `paused`) | not tried |
| held-lens | yes | 2 (`^G`, Held) / 1 (rail at 160) | Go menu | yes, 2 | yes |
| held-off | yes | 2 | visible | yes | yes |
| held-waiting | yes | 3 (`[ Intercept is off ]`) | visible button | yes | yes |
| held-request | yes | 3 +ext | visible | yes (`[ Forward ]`) | not tried |
| held-response | yes | 5 +ext (`[ Responses off ]`, `[ Forward ]`) | visible button | yes | not tried |
| held-ws-message | n/a | – | no WebSocket | – | – |
| held-editor-menu | yes | 4 +ext (right-click editor) | guessed | yes, 1 | not tried |
| held-leave-confirm | no | – | 3 strategies failed (F-MA-12) | – | – |
| message-editor | yes | 2 (dclick, click editor) | guessed | `‹ back` | yes |
| message-brief | yes | 2 | visible tab word | yes, 1 | not tried |
| message-raw | yes | 1 | visible | – | yes |
| message-hex | yes | 2 | visible tab word | yes, 1 | not tried |
| message-render | yes | 2 | visible tab word | yes, 1 | not tried |
| render-states | yes (`⚠ Image failed`) | 3 +ext, temporary project | visible | yes | not tried |
| message-truncated | yes | 2 +ext (dclick, click response pane) | visible `!` on the rule | yes | not tried |
| settings | yes | 2 (`^G`, Settings) | Go menu | yes (Go › Traffic) | yes |
| settings-section | yes | 3 | visible list | – | yes (Project/Files below the fold) |
| settings-readonly-sections | yes | 2 | visible | – | yes |
| settings-problems | n/a | – | fresh config has no problems | – | – |
| settings-keymap | yes | 3 | visible (now above `read-only`) | – | not tried |
| settings-wordlists | yes (text-input-required to add) | 3 | visible | – | not tried |
| settings-apprentice | yes | 3 | visible | – | not tried |
| settings-guard | yes | 3 (`^G`, Settings, `[x]`) | trial-and-error | yes, 1 (`[ Cancel ]`) | not tried |
| settings-api-key-remove | no (text-input-required) | – | – | – | – |
| settings-secret | no (text-input-required) | – | – | – | – |
| tutorial-forget-confirm | yes | 4 | visible button | yes, 1 | not tried |
| tutorial-map | yes | 5 (`^G`, `k`, `Esc leave`, `^G`, `k`) | trial-and-error | yes, 1 (`[ Close ]`) | not tried |
| tutorial-callout | yes | 2 (`^G`, `k Start the tutorial`) | Go menu | yes, 1 (`Esc leave`) | no (strip) |
| tutorial-strip | yes (80x24) | 2 | n/a | yes, 1 | text cut to `Someone browsed the Acme demo shop…` |
| tutorial-not-yet | no | – | Press/Do steps just wait; no "not done yet" text seen | – | – |
| tutorial-last | no | – | over budget: about 38 clicks reached chapter 4 (Map) of 8 | – | – |
| practice-tasks | yes | 2 (`^G`, `b Practice tasks`) | Go menu | yes, 1 (`[ Close ]`) | not tried |
| first-visit-tour | yes | 6 (`^G`, Settings, Tutorial, `full`, `^G`, Transmuter) | trial-and-error | yes, 1 (`[ OK ]`) | not tried |
| live-tip | yes | 7 (`^G`, Settings, Tutorial, `tips`, `^G`, Held, `[ Intercept is off ]`) | trial-and-error | yes, 1 (`[ OK ]`) | not tried |
| example-restart-confirm | yes (non-example project) | 6 (`Temporary project`, `[ Keep lens ]`, `^G`, Settings, Tutorial, `[ Open example project ]`) | visible button | yes, 1 (`[ Cancel ]`) | not tried |

Counts (98 ids): **yes 84, partial 2, no 9, n/a 3.**
- Partial: project-save-as, traffic-sockets-list.
- No: project-picker-new, project-switch-confirm, settings-api-key-remove, settings-secret (all text-input-required), traffic-peek, traffic-crumb-menu, held-leave-confirm, tutorial-not-yet, tutorial-last.
- N/a: traffic-socket-message, held-ws-message, settings-problems.

### 2. Paths per surface (120x40 unless noted)

- **Status hints, fresh start**: `20/20 │ Intercept off   Temporary · Save project as… keeps it · ^G go to · ^P palette · Space menu`. Here `^G` is at c85, `^P` at c96, `Space` at c109.
  After the toast ends: `Enter open · F8 mode · ^R recast · M-I ritual · F9 points · ^G go to · ^P palette · Space menu`. Here `F8` is at c37, `^R` at c47, `^G` at c84.
  My `click 52 39` (meant for F8, iteration-2 position) hit `^R recast` and sent #20 to Recast.
- **go** `click 86 39`. **mode** `click 38 39` (after the toast). **palette** `click 97 39`. **Space** `click 109 39`. Close with a click outside, or `Esc close`/`Esc cancel` hints (c110–114).
- **help**: Space, `click 79 33`. Close with `click 100 38` (frame `Esc close`). **quit**: Space, `click 79 34`, `[ Cancel ]` 62 22.
- **mark / act-marked**: `click 38 39`, `click 40 15`, `click 20 5`, `click 20 7`, `click 104 39` (`M-; menu`).
- **editor menu / selection**: `drag 64 2 72 2`, `click 68 2 right`. Then `Selection ▸` 80 13 › 45 13 (Pipe), 45 14 (recipe › `url-encode` 80 4), or 45 15 (Set variable).
- **row menu**: `click 30 5 right`. Rows: `Delete…` 40 23, `Comment…` 40 22, `Columns and sort…` 40 25. **header**: `click 48 1 right` (`Sort by Status`); `click 42 1 right` gives `Sort by URL`.
- **all / sockets**: `click 15 0`, then `click 16 3` / `click 16 5`. Back: `click 19 0` (`proxy`). **logger**: right-click › `Clear the log…` 40 26 / `Pause logging` 40 25. Resume with `click 22 0`.
- **exchange**: `dclick 20 8`. `brief` 45 1, `hex` 57 1, `render` 114 1, `‹ back` 11 0.
- **held**: `click 86 39`, `click 36 11`, `[ Intercept is off ]` 90 1, `[ Responses off ]` 110 1, `[ Forward ]` 5 1. Editor menu: `drag 9 4 15 4`, `click 12 4 right`, `Convert selection` 20 19.
- **first run** (`--first-run --no-example`): `click 30 5`, `[ I understand ]` 90 31, `[ Use this ]` 27 29, `[ Use this ]` 27 26, `Live tips only` 35 18, `[ Start ]` 30 23, `[ Next ▸ ]` 92 31 ×2, `[ Done ]` 94 31. At 80x24: 20 5, 70 21, 6 21, 6 18, 15 10, 10 15, 73 21 ×2, 75 21.
- **project picker**: at 160 cols `click 3 0` or `click 14 0` (`◆ example :9000`). At 120, `^P` + about 330 wheel notches to `Application: Open project…` / `Save project as…`.
- **settings**: `click 86 39`, `click 62 14`. Sections at c10: Proxy r2, Apprentice r9, Wordlists r14, Tutorial r16, Keymap r18. `[x]` 53 4. Tutorial `Help` options: `full` 47 2, `tips` 51 2. `[ Reset tutorial progress ]` and `[ Open example project ]` sit lower in the pane.
- **map card**: `click 86 39`, `click 36 12`, `Tags` 61 3 / `Note` 61 4.
- **tutorial**: `[ Next ]`. Press steps done by: a row click; status `? help` then `Esc back`; the `5xx` chip; a row; status `v peek`; `raw` on the rule; `clear`; status `Ctrl+G go to` + `Map`; `Ctrl+G go to` + `Traffic`; status `Space menu` then `Esc back`; status `Ctrl+P palette` then `Esc back`.

### 3. Friction log

- **F-MA-01** `layout-break` / `no-mouse-path` (80x24). After selecting a row there is no `v peek` hint. The status reads `7/20 │ Intercept off  Enter open · ^G go to · ^P palette · Space menu`. The Space menu (`views…` is the source menu) and the row menu have no peek row, and 150+ palette notches showed only `Target: Peek the Map card`. Clicking the selected row again does nothing.
  The tutorial's Traffic step asks for exactly this ("then v peeks").
- **F-MA-02** `mouse-target-too-small` / `inconsistent-binding`. Status hints are re-laid out when the start toast `Temporary · Save project as… keeps it` ends, about 5 s after start. At 80x24 I clicked `^G go to` (c72) and got the Space menu, because `Space menu` now sat there. At 120, the iteration-2 F8 position (c49/52) is now `^R recast` and sent #20 to Recast.
  `23 | 20/20 │ Intercept off         Temporary · Save project as… keeps it · ^G go to` → `23 | 20/20 │ Intercept off          Enter open · ^G go to · ^P palette · Space menu`
- **F-MA-03** `dead-end`. The folded-column crumb is gone at 120 and 80 (`Traffic ▾ proxy ▾   /  2xx …`). At 160, the `◆ example :9000` crumb (Host column folded) opens **Open project** instead of a column menu.
- **F-MA-04** `inconsistent-binding`. A right-click on the left of the `Status` label still opens `Sort by URL`, at 120 (c42) and 80 (c50).
- **F-MA-05** `focus-unclear`. Menu titles are inconsistent:
  - header menu: no title
  - Held editor menu: no title
  - Traffic editor and row menus: `request #N`
  - the `Columns and sort…` menu reached from the row menu: `#`
  - pivot: never `Pivot · …`
- **F-MA-06** `dead-end`. Open project: `No other projects yet  New project… creates one`; clicking the row does nothing (same as iteration 2).
- **F-MA-07** `no-mouse-path` at <150 cols. Open project / Save project as need about 330 wheel notches in the palette (it grew from about 250). The `◆ example` status segment shown with overlays is not clickable at 120.
- **F-MA-08** `inconsistent-binding`. In the example, the start toast says `Temporary · Save project as… keeps it`, but running Save project as answers `Save project as is unavailable in the example project`.
- **F-MA-09** `layout-break`. The Space band and the `Go to id` / `Pipe to shell` / `Set variable` bands still end at about column 101 at 120 cols, with the pane showing through on the right.
  `27 |  Held  0    ritual   ; search bodies   bench   0  none'; style-src 'se`
- **F-MA-10** `inconsistent-binding`. After `; search bodies` once, clicking `/` reopens the body search (`/ bodies: url, host or header …`); the placeholder still says url/host/header.
- **F-MA-11** `layout-break`. Tutorial at 80x24 is still a one-line strip with the text cut: `22 | Someone browsed the Acme demo shop… [ Show me ]   [ Next ]  [ Back ]  [ Skip ]`.
- **F-MA-12** `dead-end`. Leaving Held with 1 pending never asks (Go › Traffic; `Held ▾` › Go to Traffic; `Held ▾` › Go to Recast). The status keeps `Intercept on · 1 pending`.
- **F-MA-13** `hidden-affordance`. In the Tags dialog the status hint `Esc close` (c110–114) does nothing on click; only `[ Done ]` closes it. Elsewhere `Esc close` hints are clickable.
- **F-MA-14** `inconsistent-binding`. Tutorial Press steps for Space and palette complete only after the overlay is closed with `Esc back`, which the step text does not say. During the `?` step the callout turns into a top strip (`Tutorial · Look around Esc closes it…`).
- **F-MA-15** `hidden-affordance`. `Tutorial paused · Ctrl+G k continues` is plain text, not clickable.
- **F-MA-16** naming. Classic names remain:
  - `Select one in Logger` (Traffic all)
  - `Select one in HTTP history` (empty Traffic)
  - `…leaves the Logger / Proxy history…` (Clear the log)
  - `Requests show up in Proxy › HTTP history. Set the scope in Target` (walkthrough 4)
- **F-MA-17** `hidden-affordance`. A Settings checkbox toggles only on `[x]`; a label click just selects the row (status `Space toggle`). In Tutorial `Help`, clicking the `•` before `full` does nothing; only the word does.
- **F-MA-18** `focus-unclear` (colour-only). The walkthrough platform tabs `[Firefox]` (base colour) vs the others (accent) differ by colour only.
- **F-MA-19** `focus-unclear`. Settings Sections show stray letters on four rows only (`h Tutorial`, `v Tools`, `x Actions`, `z Project`), and they vanish when the right pane is focused.
- **F-MA-20** `hidden-affordance`. After `‹ back` the right side of the context line drops `#7 · proxy · <time>` until another row is clicked.
- **F-MA-21** `inconsistent-binding`. The Traffic sockets view's context line shows `all  proxy  sockets` as plain words, while proxy/all views show `proxy ▾`/`all ▾`.
- **F-MA-22** `dead-end` (intermittent, once). Space › `copy as…` (c30 r33) right after start closed the band with no menu. The same click opened `Copy as` on the next three tries.
- **F-MA-23** `inconsistent-binding`. With `--first-run --no-example` no `The lens shell is now the default` note appeared. With `--no-example` alone it pops up about 5 s after the project opens, over whatever the user is clicking.

### 4. Regressions (compared with iteration 2)

Worse:
- traffic-peek (80x24): it took 2 clicks (row, `v peek`); now there is no mouse path (F-MA-01).
- traffic-crumb-menu: it took 1 click on the host crumb; now there is no crumb at 120/80, and the 160 crumb opens Open project (F-MA-03).
- status-line hint positions shift more: the start toast re-lays the hints after about 5 s, so a click lands on the wrong hint (F-MA-02).
- project-picker-open / project-save-as at 120: about 330 palette notches instead of about 250–260.
- lens-default-note: it showed right after `Temporary project`; now it appears late, and not at all in the first-run flow (F-MA-23).

Better:
- traffic-chip-filters: chips `2xx 3xx 4xx 5xx scope` now show at 120 in the example (iteration-2 F-MA-01 fixed).
- project-picker-open at ≥150 cols: 1 click on `◆ example` instead of about 252.
- entity-tags / entity-note: 3 clicks through the clickable `Tags`/`Note` rows of the Map card (was 4, right-click menu).
- quit dialog: no longer cut short (`The proxy on 127.0.0.1:8080 will stop` fits; iteration-2 F-MA-18 fixed).
- 80x24: `^G go to` shows from the start, without first clicking a row (iteration-2 F-MA-21 fixed).
- logger-paused: reached in full (`paused · 1 left out`), and the `paused` chip resumes in 1 click.
- terminal-choice: it says plainly `HEXE could not tell which terminal this is` instead of implying detection (iteration-2 F-MA-22 addressed).
- row menu at 80x24: `▾ 4 more` scrolls to `Comment…`/`Delete…`/`Columns and sort…` in one click.
- The Help overlay frame's `Esc close` is clickable.


---

## Group B

## Nav report: mouse-only, group B (session msB3, iteration 3)

Sections: Map lens (Target), Findings lens, Signals lens (Oracle, Canary), Jobs lens (tools + scans), Dashboard, Extensions and plugin tabs.
120x40 first, then an 80x24 pass. No key events were sent. No nmap/ffuf/nxc/sslscan/subfinder/Chromium on PATH, no D-Bus session (no keychain).

Notation: `L` = click the lens chip (`Traffic ▾`, col 3 row 0). It opens the Go to list. `Go X` = click that row (at 120x40: Traffic 3, Map 5, Findings 6, Signals 7, Jobs 8, Dashboard 15, Extensions 16, Settings 17, `◇ Hosts seen` 18 once plugins are loaded; the same rows at 80x24). Counts are actions from a fresh launch.
Way back is `L` + `Go to Traffic` (2 clicks) from every lens and from the plugin tab. Dialogs close with `[ Cancel ]`/`[ Close ]`. Menus close when you click outside them.
Status-line hints are clickable. I aimed at them using the attribute digest (bold key letters), because the text grid sometimes shows them a column or two off.

### 1. Summary table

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

### 2. Path per surface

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

### 3. Friction log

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

### 4. Regressions (compared with `ux-loop/iter-02/parts/nav-report-mouse.B.md`)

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


---

## Group C

## Navigation report: mouse-only, group C (Apprentice, Recast, Ritual, Insertion points and Quick Cast, Transmuter, Comparer), iter-03

Session `msC3`. Size is 120x40 unless noted. `start` means the example project (`--example`). No key events were sent. Action counts are the clicks, drags, wheel events, resizes and waits after `start`, counted as in iter-02.

Abbreviations used in the paths:
- **LC** = `click 2 0`, the lens chip (`Traffic ▾`, `Recast ▾`, …). It opens the Go-to menu.
- **GT X** = click the "Go to X" row in that menu: Traffic `10 3`, Map `10 5`, Apprentice `10 9`, Recast `10 11`, Ritual `10 12`, Transmuter `10 13`, Comparer `10 14`. Same rows at 80x24.
- **PAL** = click `^P palette` in the status-line hints (col ~94–104, it moves with the other hints).
- **SEND-R** = `click 20 7 right` on Traffic row #6, `click 25 9` (Send to Recast), then click the toast `✓ Sent to Recast #1 · Alt+Shift+R shows it` (`click 70 39`), which opens Recast. **SEND-I** = the same with `click 25 10` (Send to Ritual) and a click on the toast `✓ Sent to Ritual #1` (`click 66 39`).
- **NOEX** = `start --no-example`, `click 30 5` (Temporary project), `click 62 23` ([ Keep lens ]).
- **SPC** = click `M-; menu` in the status line (opens the Space menu).

Way back to the start view: **LC, then GT Traffic (2 clicks)** from every lens and tool unless the row says otherwise. I checked it from Comparer and Recast.

Counts (95 ids): **yes 63 · partial 8 · no 14 · n/a 10**.

### 1. Summary table

| id | reached | actions | discovery | way back | 80x24 ok |
|---|---|---|---|---|---|
| apprentice-window | yes | 3 (LC, GT Apprentice, status hint `M-Sh-A window`) | visible hint | yes, click outside + 2 | yes (as sheet) |
| apprentice-sheet | yes (80x24) | 3 (LC, GT, hint `30 23`) | visible hint | yes, click above the sheet + 2 | yes |
| apprentice-window-off | yes | 3 | visible hint | yes, 3 | yes |
| apprentice-window-connected | partial (no client: `waiting for an MCP client`) | 7 (NOEX, LC, GT, wait 6, hint, [ Start ]) | visible ([ Start ]) | yes, 3 | not tried |
| apprentice-window-halted | yes | 8 (+ `[ Halt ]` in the window title) | visible button | yes, 3 | not tried |
| apprentice-window-tier2 | partial (no pending card) | 8 (NOEX, LC, GT, PAL, wheel ×10, click row) | palette | yes, 3 | not tried |
| apprentice-card-recipe | n/a | – | needs an MCP client handing work back | – | – |
| apprentice-card-note | n/a | – | needs an MCP client | – | – |
| apprentice-card-send | n/a | – | needs an MCP client at Tier 2 | – | – |
| apprentice-card-refusal | n/a | – | needs an MCP client | – | – |
| apprentice-about-menu | no | 3 strategies (left click, right click on `about`; palette "What the question is about", Apprentice off and on) | – | – | – |
| apprentice-thread-switcher | n/a | – | needs the local model driver | – | – |
| apprentice-prompt-states | n/a | – | needs a local model | – | – |
| apprentice-remote-consent | n/a | – | needs a remote model | – | – |
| apprentice-tier2-confirm | no | palette "Start the Apprentice (Tier 2…)" starts Tier 2 at once (F-MC-02) | – | – | – |
| apprentice-import-recipe | n/a | – | needs a recipe card | – | – |
| tier3-run-panel | partial (opens; Tier 3 off, no model) | 6 (LC, GT, PAL, wheel down 30, wheel up 14, click row) | palette | yes, status hint `Esc hide` only (F-MC-03) | not tried |
| tier3-approvals | partial (`nothing waiting`) | 7 (+ `Approvals` tab) | palette + visible tab | yes, `Esc hide` hint | not tried |
| apprentice-lens | yes | 2 | Go-to menu | yes, 2 | yes |
| apprentice-inbox | yes | 2 | default view | yes, 2 | yes |
| apprentice-thread | yes | 3 | visible view word | yes, 2 | yes (via `▾` dropdown, F-MC-04) |
| apprentice-activity | yes | 3 | visible view word | yes, 2 | yes |
| apprentice-cage | yes | 3 | visible view word | yes, 2 | yes (via `activity ▾` dropdown) |
| apprentice-memory | yes | 3 | visible view word | yes, 2 | yes |
| apprentice-memory-proposal | n/a | – | needs memory written by the agent | – | – |
| apprentice-memory-confirms | yes (`Wipe Apprentice memory`) | 8 (NOEX, LC, GT, PAL, wheel down 30, wheel up 14, click row) | palette | yes, [ Cancel ] | not tried |
| apprentice-delete-handoffs | yes | 7 (NOEX, LC, GT, PAL, wheel ×10, click row) | palette | yes, [ Cancel ] | not tried |
| recast | yes | 2 | Go-to menu | yes, 2 | yes |
| recast-empty | yes | 2 | Go-to menu | yes, 2 | yes |
| recast-request | yes | 3 (SEND-R) | visible toast hint | yes, 2 | yes |
| recast-response | yes | 4 (+ [ Cast ]) | visible button | yes, 2 | yes |
| recast-stacked | yes | resize to 72 cols | layout | yes, 2 | n/a (<80); see F-MC-19 |
| recast-in-flight | no | a cast takes 0 ms; the state is never on screen | – | – | – |
| recast-error | no | text-input-required ([ + New ] then [ Cast ] says `Set the target first · Enter sets it`) | – | – | – |
| recast-attempts | yes | 5 (second [ Cast ]) | visible | yes, 2 | yes |
| recast-change-marks | yes | 10 (SEND-R, Cast Settings, drag, `sel`, [ Transmute… ], pick, [ Apply ], one more click to redraw) | trial | yes, 2 | not tried |
| recast-length-warning | partial | 3 (only `auto length` in the rule; a mismatch needs typing) | visible | yes, 2 | yes |
| recast-withheld-vars | no | text-input-required (`{{var}}`) | – | – | – |
| recast-hook-note | no | no hooks set up; not attempted | – | – | – |
| recast-rename | yes | 5 (SEND-R, right-click item, Rename tab) | trial (right-click) | yes, [ Cancel ] + 2 | yes |
| recast-close-confirm | yes | 12 (change-marks path + right-click item + Close tab) | trial | yes, [ Cancel ] + 2 | not tried |
| recast-tab-menu | yes | 4 (SEND-R, `click 12 0 right`) | trial (right-click) | yes, click outside + 2 | yes |
| recast-template-picker | no | Map › service right-click › Run ▸ lists only ffuf rows; right-click on the node card gives the same menu | – | – | – |
| recast-follow-redirect | partial | 5 (right-click #4 POST /login, Send to Recast, toast, [ Cast ], [ Follow redirect ]): follows at once, no modal | visible button | yes, 2 | not tried |
| cast-settings | yes | 4 | visible button | yes, 2 | yes |
| cast-settings-options | yes | 5 (`opts`) | visible tab | yes, 2 | not tried |
| cast-settings-selection | yes | 6 (drag in the request, `sel`) | visible tab | yes, 2 | not tried |
| cast-edit-decoded | yes | 7 | visible button | yes, [ Cancel ] | not tried |
| cast-transmute-selection | yes | 7 | visible button | yes, [ Cancel ] | not tried |
| recast-group-dialog | yes | 4 ([ Group… ]) | visible button | yes, [ Cancel ] | yes |
| recast-group-bar | yes | 5 ([ Add ]) | visible | yes, 2 | yes ([ + New ] drops off) |
| recast-cast-group-confirm | no | [ Cast group ] and bench menu › Cast group both send at once | – | – | – |
| recast-group-delete | yes | 8 (chip `▾`, Group…, [ Delete group ]) | visible | yes, [ Cancel ] ×2 | not tried |
| recast-not-sent | no | needs a failing group | – | – | – |
| recast-bench-menu | yes (≥150 cols) | 5 (SEND-R, resize 160, right-click bench item) | trial | yes, click outside | n/a |
| recast-marked-menu | yes (≥150 cols only) | 8 (SEND-R, resize 160, `F8` hint, Mark rows, click bench item, `Enter act` hint) | visible hints | yes, `Esc leave` hint | n/a (F-MC-09) |
| ritual | yes | 2 (3 with a template: SEND-I) | Go-to menu / toast | yes, 2 | yes |
| ritual-template | yes | 3 | trial (right-click) + toast | yes, 2 | yes |
| ritual-positions | yes | 4 ([Auto §]) | visible | yes, 2 | yes |
| ritual-payloads | yes | 4 (`Payloads`) | visible tab | yes, 2 | yes |
| ritual-oracle-payloads | yes | 11 (SEND-I, Payloads, 1 click to select the Type row, 6 clicks on `›`) | trial-and-error (F-MC-06) | yes, `›` wraps to Simple list | not tried |
| ritual-options | yes | 4 | visible tab | yes, 2 | yes |
| ritual-out-of-scope | no | excluded the host in Map, ▶ Start: `Replace 60 results?` then a toast `Not started · 127.0.0.1 is excluded from sc…`, no modal (F-MC-17) | – | – | – |
| ritual-results | yes | 10 (SEND-I, [Auto §], Payloads, select, ›, ›, Options, ▶ Start) | visible | yes, 2 | yes |
| ritual-results-menu | yes | 11 (right-click a row) | trial | yes, click outside | not tried |
| ritual-results-marked | yes | 12 (Mark as A) | menu | yes, 2 | not tried |
| ritual-quick-cast-results | yes | 9 (insertion path, New Cast…, Save, [ Run ]) | menu | yes, 2 | yes |
| insertion-mode | yes | 5 (SEND-R, SPC, `scan points…`) | visible hint | yes, `Esc leave` hint, then 2 | yes (same path) |
| insertion-dropdown | yes | 6 (click a candidate) | trial | yes, click outside (stays in the mode) | yes |
| insertion-no-checks | no | 4 points tried (path.segment 4, param.value 11, header.value:standard 8, cookie) all had checks | – | – | – |
| quick-cast-menu | yes | 6 (SEND-R, drag `hexe`, right-click, Quick Cast…) | menu | yes, click outside | not tried |
| quick-cast-new | yes | 7 | menu | yes, [ Cancel ] | yes |
| quick-cast-from-file | partial | 7: opens; File needs typing (text-input-required) | menu | yes, [ Cancel ] | not tried |
| quick-cast-proposed | n/a | – | needs an Apprentice proposal | – | – |
| quick-cast-overwrite | yes | 17 (New Cast › Save `config` › Run, then LC, GT Recast, SPC, scan points, point, New Cast…, Save, Run) | trial | yes, [ Cancel ] | not tried |
| transmuter | yes | 2 | Go-to menu | yes, 2 | yes |
| transmuter-jwt | no | no JWT in the example traffic; typing needed (text-input-required) | – | – | – |
| transmuter-decode-picker | yes | 6 (Traffic row 7, drag cookie, right-click, Send to Transmuter, toast, `Decode as ▾`) | visible | yes, 2 | not tried |
| transmuter-panel-menu | yes | 8 (+ Base64 decode, right-click Output 1) | trial (right-click) | yes, click outside | not tried |
| recipe-view | yes | 3 (`recipe` in the context line) | visible | yes, 2 | yes |
| recipe-add-operation | yes | 3 at 120 (Operations pane); 5 at 80x24 (right-click › Add step…) | visible / trial | yes | yes |
| recipe-step-menu | yes | 6 (recipe, click + click an operation, right-click the step) | trial (right-click) | yes, click outside | not tried |
| recipe-suggest | yes | 6 (right-click empty recipe area › Suggest recipe…) | trial | yes, [ Close ] | not tried |
| recipe-open | yes | 5 (menu Open…) | trial | yes, [ Cancel ] | not tried |
| recipe-save-as | yes | 7 (needs a step; greyed `empty recipe` otherwise) | trial | yes, [ Cancel ] | not tried |
| recipe-details | yes | 7 | trial | yes, [ Cancel ] (click outside does nothing) | not tried |
| recipe-share | no | menu Share… and context-line `share` only toast `✓ Share string copied` | – | – | – |
| recipe-export | yes | 7 | trial | yes, [ Cancel ] | not tried |
| recipe-import | yes | 7 | trial | yes, [ Cancel ] | not tried |
| recipe-hmac-key | partial | ~13 (wheel the operations list to HMAC, click + click): inline `Key hex ▾` field, no modal, needs typing | trial | yes | not tried |
| recipe-failed | no | recipe Input can't be filled by mouse (text-input-required) | – | – | – |
| comparer | yes | 2 | Go-to menu | yes, 2 | yes |
| comparer-list-menu | yes | 6 (2× right-click row › Send to Comparer (response), toast, right-click item) | trial (right-click) | yes, click outside | not tried |
| comparer-diff-menu | yes | 8 (+ Words, right-click the diff) | trial | yes, click outside | not tried |
| comparer-stacked | yes | resize to 70 cols | layout | yes | n/a |

### 2. Path per surface (exact, from a fresh launch)

#### Apprentice
- **lens / views:** LC, GT Apprentice. Views: `click 22 0` thread, `31 0` activity, `40 0` cage, `47 0` memory, `16 0` inbox.
- **window:** LC, GT Apprentice, `click 38 39` (`M-Sh-A window`) → `┏ Apprentice ━━ off · local ━┓`. The window's status line now has `^P palette` and `M-; menu`. `click 20 10` (outside) hides it.
- **about-menu (not reached):** `click 53 20`, `click 65 20 right`, `click 110 39` (opened the Space menu; no about row), then PAL, `scroll 50 12 down --count 10`, `click 50 17` "What the question is about": palette closes, nothing opens. Repeated with the Apprentice started (`click 53 20`; PAL, wheel 14, `click 50 5`): same.
- **example project:** [ Start ] (`click 55 26`) → toast `The Apprentice is unavailable in the example project`.
- **connected / halted / Tier 2 (`--no-example`):** NOEX, LC, GT, `wait 6` (the toast `✗ Proxy not started: port in use` hides the hint), `click 62 39` (`M-Sh-A window`), `click 55 26` [ Start ] → `┏ Apprentice ━[ Halt ]━━ Tier 1 read-only · local ━┓`, `> waiting for an MCP client · listening on 127.0.0.1:8072`. `click 66 19` ([ Halt ]) → `Halted at 17:37:12.`. PAL `click 96 39`, `scroll 50 12 down --count 10`, `click 50 10` → `Tier 2 scope-caged send · local` at once, no confirm.
- **Tier 3:** PAL `click 101 39`, `scroll 50 12 down --count 30`, `scroll 50 12 up --count 14`, `click 50 17` (Tier 3 run panel) → `┏ Apprentice · Tier 3 run`, `model endpoint not configured`. `click 93 16` (Approvals) → `nothing waiting · sends that need you appear here`. `click 20 20` (outside) does nothing; `click 76 39` (`Esc hide`) closes it.
- **memory confirm / delete handoffs:** PAL, wheel down 30, up 14, `click 50 15` → `┏ Wipe Apprentice memory`, [ Cancel ] `66 22`. PAL, wheel down 10, `click 50 11` → `┏ Delete finished handoffs` (text cut with `…`), [ Cancel ] `70 22`.

#### Recast
- **request / response / attempts:** SEND-R (`click 20 7 right`, `click 25 9`, `click 70 39`) → `Recast ▾ 1 GET /search`. `click 3 1` [ Cast ] → `attempts 1 200`; again → `1 200  2 200`.
- **tab menu / rename / close:** `click 12 0 right` → menu; Rename `click 20 1` → `┏ Rename tab`, [ Cancel ] `63 21`; Close `click 20 4` on an edited tab → `┏ Close tab?` `Recast #1 has unsent edits`, [ Cancel ] `66 22`.
- **Cast Settings:** `click 100 1`; `opts` `click 115 22`; `drag 33 10 56 10`, `sel` `click 99 22` → `▸ base64-decode {"theme":"light"}`; [ Edit decoded ] `click 85 28` → `┏ Edit decoded`, [ Cancel ] `40 21`; [ Transmute… ] `click 103 28` → picker; `click 30 19` (base64-encode); [ Apply ] `click 26 26`.
- **change marks:** after Apply the context line shows `•` and `draft`, the gutter has no `▎` until `click 30 30` → `  6▎Cookie:`.
- **group:** `click 82 1` → `┏ Group`; `click 49 21` [ Add ] → `[ Cast ]  [ Cast group ]  group Group 1 · 1 of 1 ▾`; `click 15 1` casts at once (`3 200`). `click 40 1` (chip) → mode list + Group…; `click 20 10` → full dialog; `click 56 23` → `┏ Delete group?`; [ Cancel ] `69 22`, [ Cancel ] `48 22`.
- **Mark rows / bench:** `click 76 39` (`F8 mode`; at that moment `F8` sat at cols 75–76) → `┏ Mode`; `click 50 15` Mark rows → status `Mark rows · 0 marked … Space mark · Enter act · a all · c clear · M-; menu · Esc leave`. At 120 cols nothing on screen can be marked; `a all` (`click 80 39`) leaves `0 marked`. `resize 160 40` → rail with `Bench ▼ Group 1 / GET /search`; `click 6 12` → `+ GET /sear…`, `1 marked`; `click 112 39` (`Enter act`) → `┏ Act on 1 marked ┓ ▸ Group 1 item…`. `click 154 39` (`Esc leave`). `click 6 12 right` → bench menu (`Cast group  Shift+F5`, …); its Cast group row casts at once.
- **new / error:** `click 113 1` [ + New ] → `to not set · Ctrl+L or click to set it`; `click 3 1` → `to https://`, `Set the target first · Enter sets it`.
- **follow redirect:** `click 20 5 right`, `click 25 9`, `click 70 39`, `click 3 1` → `attempts 1 302`, `[ Follow redirect ]`; `click 18 1` follows at once (`GET /account`, `▎` marks shown at once here).
- **template picker (not reached):** LC, GT Map, `click 15 3 right` (9001 http) → `Run ▸` (`click 20 14`) lists `ffuf: common paths / raft-small directories  not installed`. `click 70 12 right` on the node card gives the same menu.

#### Ritual
1. SEND-I: `click 20 7 right`, `click 25 10`, `click 66 39` (toast `✓ Sent to Ritual #1`, no "shows it" text) → `Ritual ▾ 1 GET /search?q=hexe&sort…`, `no positions`.
2. `click 98 5` [Auto §] → `Template · 6 §`.
3. `click 14 1` Payloads. `click 42 5` (`›`) only selects the row (`▸Type`); the next `click 42 5` → `Wordlist file`; `click 16 5` (`‹`) → back to `Simple list`. Five more `›` → Numbers, Case modification, Character blocks, Null payloads, `Oracle payloads` (`✗ Oracle is off`, `Alt+Shift+C shows how to turn it on`; `click 25 10` on that line does nothing).
4. `›` ×3 → Numbers; `click 24 1` Options; `click 112 1` ▶ Start → `60/60 · finished · 29 outliers`.
5. `click 10 7 right` → row menu; `click 20 20` Mark as A → `Results · 1 marked`, row `A`.
6. Out of scope: LC, GT Map, `click 15 3 right`, `click 20 10` (Exclude from scope) → `9001 http … excluded`; LC, GT Ritual, `click 112 1` → `┏ Replace 60 results?` (`The requests stay in Proxy › HTTP history`), `click 51 21` [ Start attack ] → toast `✗ Not started · 127.0.0.1 is excluded from sc…`.

#### Insertion points and Quick Cast
1. SEND-R, `click 112 39` (`M-; menu`; the toast hides `F8 mode`), `click 32 28` (`pick scan points…`) → status `INSERTION  1/9 path.segment`, legend on row 38.
2. `click 19 3` → `┏ param.value · 11 checks match`.
3. `click 25 13` New Cast… → `┏ New Cast → 127.0.0.1:9000`; `click 49 21` Save → `config`; `click 51 26` [ Run ] → `Ritual ▾ 1 Quick Cast: New Cast`, 256 results.
4. Again: LC, GT Recast, SPC, scan points, `click 19 3`, `click 25 14` (New Cast… moved down one row after the saved Cast was added), Save, [ Run ] → `┏ Overwrite the saved Cast?` (path cut with `…`).
5. From file: dropdown `click 25 13` → `┏ Quick Cast from file → 127.0.0.1:9000` (File needs typing).
6. A click on request text that is not a candidate (`click 30 9`, Proxy-Connection) leaves the mode silently; a click in the response pane (`click 100 30`) keeps it (F-MC-11). Re-entering by `F8` hint: `click 58 39` (the hint now at cols 58–59), `click 40 14`.
7. Quick Cast menu: `click 100 30` (close dropdown), `click 114 39` (`Esc leave`), `drag 18 3 22 3`, `click 19 3 right`, `click 25 16` Quick Cast… → `┏ Quick Cast · 4 bytes: hexe → 127.0.0.1:9000`.

#### Transmuter
- **Panels:** `click 20 8` (Traffic row 7), `drag 91 7 115 7`, `click 94 7 right`, `click 85 11` (Send to Transmuter), `click 70 39` (toast `✓ Sent 24 B to Transmuter`) → `Input · 24 B`. `click 15 2` Decode as ▾, `click 18 10` Base64 decode → `Output 1 · Base64 decode · 17 B`. `click 20 24 right` → panel menu.
- **Recipe:** `click 24 0` → `Operations · 146`, `Recipe · 0 steps`, Input `No input yet`. Context line now has `open save share`. `click 5 5` selects Upper case, a second `click 5 5` adds it. `click 20 15 right` → step menu. `click 20 25 right` → recipe menu (opens one row above the click). Suggest recipe… `click 25 26` → `┏ Suggest recipe · after step 1`, [ Close ] `65 29`. Open… `25 29`, Save as… `25 31`, Details… `25 32`, Import… `25 34`, Export… `25 35`. `click 114 0` (`share`) → toast `✓ Share string copied`.
- **HMAC:** `scroll 20 6 down --count 40`, then up 6 ×4, down 15, up 9, down 4 → `HMAC  key`; `click 5 8` ×2 → step `? HMAC fill in`, `Key hex ▾`. The wheel step size varies (one 4-notch wheel moved ~5 rows, the next ~25).

#### Comparer
1. `click 20 7 right`, `click 25 13` (Send to Comparer (response)).
2. `click 20 21 right` (menu opens at row 12), `click 25 25`.
3. `click 66 39` (toast `✓ Sent to Comparer #2`) → Comparer with both items. `click 12 13` (Words) → `◂ 1/8 ▸`.
4. `click 10 2 right` → `┏ #1 · Proxy #6 · response` item menu; `click 20 20 right` → diff menu.
5. `resize 70 24` → lists stacked above the diffs.

#### 80x24 pass
Replayed: Apprentice lens + views + sheet (`click 30 23`); SEND-R (toast `click 40 23`), [ Cast ], Cast Settings (`click 60 1`), Group… (`click 43 1`), [ Add ] (`click 27 13`), tab menu; insertion via SPC (`click 73 23`) › `scan points` (`click 26 12`), dropdown, New Cast…, [ Run ] (`click 31 18`); Ritual tabs; Transmuter recipe + right-click › Add step… (`click 25 5`); Comparer; Recast stacked at 72x30. Everything reached at 120x40 in that list was reachable at 80x24. Changes: F-MC-04, F-MC-10, F-MC-19, F-MC-20.

### 3. Friction log

- **F-MC-01** `dead-end`
  - Snapshot: `┃ about  no selection attached ┃`
  - Expected: a click on `about` opens the about menu. Left click, right click and the palette row "What the question is about" do nothing, with the Apprentice off and on.
- **F-MC-02** `dead-end`
  - Snapshot: `┏ Apprentice ━[ Halt ]━━ Tier 2 scope-caged send · local ━┓`
  - Expected: `Start the Apprentice at Tier 2?` first. The palette row starts Tier 2 at once.
- **F-MC-03** `modal-trap`
  - Snapshot: `┃ Run  Plan  Activity  Facts  Coverage  Approvals ┃ … [ Start ]  [ Goal ]`
  - A click outside the Tier 3 panel does nothing; the only mouse exit is the status hint `Esc hide`. The panel has no close button.
- **F-MC-04** `layout-break`
  - Snapshot (80x24): `0 | Apprentice ▾ activity ▾   / filter…   observer off · example project`
  - In activity and thread the view words fold into `activity ▾`; in inbox/cage/memory they are spelled out. The same column hits a view word or the filter depending on the current view (`click 40 0` hit `cage` once and the filter once).
- **F-MC-05** `focus-unclear`
  - Snapshot: `10 |  6 Cookie: sid=demo-0001; prefs=ZXlKMGFHVnRaU0k2SW14cFoyaDB│`
  - After Transmute… › [ Apply ] the gutter `▎` change mark appears only after the next click (`  6▎Cookie:`).
- **F-MC-06** `hidden-affordance`
  - Snapshot: ` ▸Type          ‹ Simple list ›`
  - The first click on `›` only selects the row; nothing says a second click is needed. After that each click steps (`‹` now goes back).
- **F-MC-07** `dead-end`
  - Snapshot: `[ Cast ]  [ Cast group ]  group Group 1 · 1 of 1 ▾` → `attempts … 3 200`
  - Expected: `┏ Cast group?`. [ Cast group ] and the bench menu's `Cast group  Shift+F5` send at once.
- **F-MC-08** `dead-end`
  - Snapshot: `[ Cast ]  [ Follow redirect ]` → `Recast ▾ 1 GET /account … attempts 1 302  2 302`
  - Expected: `┏ Follow redirect?`. The button follows at once.
- **F-MC-09** `no-mouse-path`
  - Snapshot (120 cols): `39 | Mark rows · 0 marked │ Intercept off   Space mark · Enter act · a all · c clear …`
  - In Recast below 150 cols, Mark rows starts but no bench is on screen, so there is nothing to click; `a all` leaves `0 marked`. It only works with the rail (≥150 cols).
- **F-MC-10** `hidden-affordance`
  - Snapshot: `39 | Recast │ Intercept off  3:19 │ ◆ example   ^Space cast · F8 mode · …` vs `… 8:1 │ ◆ example    ^Space cast · F8 mode`
  - The `F8 mode` hint moves with the width of the cursor position (cols 57, 58, 75) and is hidden by toasts, which stay through several clicks (`✓ Sent to Recast #1` stayed for 5 actions). At 80 cols there is no `F8 mode` hint in Recast; insertion is reached through `M-; menu` › `scan points`.
- **F-MC-11** `inconsistent-binding`
  - Snapshot: `39 | INSERTION  2/9 param.value …` → (click on `Keep-Alive`) → `39 | Recast │ Intercept off  5:27 …`
  - In insertion mode a click on request text that is not a candidate leaves the mode with no message; a click in the response pane or outside a dropdown keeps it.
- **F-MC-12** `text-input-required`
  - Snapshot: `0 | Recast ▾ 1 GET /search  2 New request  to https://` / `Set the target first · Enter sets it`
  - The error state, the `{{var}}` notice, Quick Cast from file, the JWT view, the HMAC key and recipe failure all need typed text.
- **F-MC-13** `text-input-required`
  - Snapshot: `─ Input ─── No input yet · Type or paste here`
  - Send to Transmuter fills only the panels Input; the recipe view's Input stays empty, so a recipe can't be run by mouse.
- **F-MC-14** `dead-end`
  - Snapshot: `39 | Transmuter │ …   ✓ Share string copied`
  - Expected: `┏ Share <name>`. Share… (menu) and `share` (context line) only copy.
- **F-MC-15** `layout-break`
  - Snapshot: `13 |  Compare: Words  Bytes    ◂  1/8  ▸  Modified    Text  Hex    Modified  Removed  Added`
  - After Words the toolbar shows `Modified` twice at 120 cols.
- **F-MC-16** `layout-break`
  - Snapshot: `┃Deletes every handoff that no longer needs you, and the…┃` / `┃  Restore automatic tit…  not named by the Apprentice ┃` / `┃/tmp/hexe-harness-msC3-…/config/casts/new-cast.t…┃` / `✗ Not started · 127.0.0.1 is excluded from sc…`
  - Dialog, menu and toast text is cut with `…`.
- **F-MC-17** `dead-end`
  - Snapshot: `┏ Replace 60 results? ━┓ … The requests stay in Proxy › HTTP history` → `✗ Not started · 127.0.0.1 is excluded from sc…`
  - Expected: `┏ Attack a host out of scope?`. An excluded host is refused by a cut-off toast after a different confirm; that confirm names `Proxy › HTTP history`, which is not a place in this shell (Traffic).
- **F-MC-18** `focus-unclear (colour-only)`
  - Snapshot: `4 |  1 GET /search?q=hexe&sort=name&page=1 HTTP/1.1` (`search`, `hexe`, `name`, `1` on bg #5f0000)
  - Ritual positions in the template are a dark-red background only; no `§` characters.
- **F-MC-19** `layout-break`
  - Snapshot (72x30): `1 | [ Cast ]  [ Cast group ]  group Group 1 ▾                   [ Group… ]` / `16 |─ Response · 890 B · 1 ms ───` / `20 |─ Cast Settings ───`
  - Stacked Recast with Cast Settings open: the bar loses `[ Cast Settings ]` and `[ + New ]`, so Cast Settings can't be closed by mouse, and the response gets 3 rows.
- **F-MC-20** `layout-break`
  - Snapshot (80x24): `23 | Transmuter │ Intercept off │ ◆ example    · ^G go to · ^P palette · Space menu`
  - A stray `·` with an empty hint before it in the status line (Transmuter recipe at 80, Comparer at 70, Recast at 72).
- **F-MC-21** `no-mouse-path`
  - Snapshot: `✗ Oracle is off · not configured or not agreed to` / `Alt+Shift+C shows how to turn it on`
  - The way to turn Oracle on is given only as a key; clicking the line does nothing.
- **F-MC-22** `hidden-affordance`
  - Snapshot: `39 | … ✓ Sent to Ritual #1 · ^G go to …` / `✓ Sent 24 B to Transmuter` / `✓ Sent to Comparer #2`
  - Clicking these toasts opens the tool, but only the Recast toast says so (`Alt+Shift+R shows it`); the others look like plain notices.
- **F-MC-23** `dead-end`
  - Snapshot: `┃▸ ffuf: common paths             not installed ┃`
  - Expected: a template picker (`Plain GET (no session)` …) from a service. Run ▸ lists only ffuf rows; no path found.

### 4. Regressions (compared with `ux-loop/iter-02/parts/nav-report-mouse.C.md`)

Worse:
- **insertion-mode (F-MC-11):** a stray click on non-candidate request text now drops the mode silently. In iter-02 I only clicked outside dropdowns, which kept it, so this may not be new.
- **recast-stacked (F-MC-19):** at 72 cols with Cast Settings open, the bar loses `[ Cast Settings ]`/`[ + New ]` and the response gets 3 rows. In iter-02 at 72 cols Request and Response had about equal rows, but Cast Settings was closed then, so it is not a like-for-like comparison.
- **status line at narrow widths (F-MC-20):** a stray `·` separator, not seen in iter-02.

Better:
- **recast-request and everything after it:** the `Sent to Recast` toast opens Recast (4 → 3 actions). Ritual, Transmuter and Comparer toasts open their tools too (decode-picker 7 → 6, comparer-list-menu 7 → 6).
- **apprentice window:** `^P palette` and `M-; menu` are in its status line; no more accidental halt (iter-02 F-MC-02 fixed). A visible `[ Halt ]` button is in the window title.
- **recast-marked-menu:** no → yes. Mode › Mark rows now starts the mode, names it in the status line with clickable hints, and marks bench items (at ≥150 cols).
- **insertion-mode:** 7 → 5 (Space menu › scan points; no wait for the toast).
- **quick-cast-menu:** 7 → 6; quick-cast-new 9 → 7.
- **ritual-payloads / oracle-payloads:** once the row is selected, single clicks step the type and `‹` goes back (iter-02 needed double-clicks and `‹` went forward).
- **recipe-add-operation:** click to select, click again to add (no double-click needed; iter-02 F-MC-20).
- **comparer-list-menu:** the item menu is titled `#1 · Proxy #6 · response` (iter-02 F-MC-17 fixed).
- **Transmuter recipe:** `open save share` are clickable in the context line.
- **tier3-run-panel:** 9 → 6 (no NOEX needed).
