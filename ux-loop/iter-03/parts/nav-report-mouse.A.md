# Navigation report: mouse only, group A (session msA3, iteration 3)

I sent no key events. Requests from outside the app were used only to set up preconditions; `+ext` marks those paths. They were curl through the proxy on 127.0.0.1:8080, and a local `python -m http.server` serving a 1.1 MiB text file and a corrupt PNG.
In the example project the proxy refuses upstreams other than the demo shop (`Request failed: refused: http://127.0.0.1:9472`), so I used a temporary project (`--first-run --no-example`) for the truncated body and the failed render.
Action counts are mouse events (click, dclick, drag, scroll) from a fresh launch at 120x40, unless a note says otherwise.

## 1. Summary table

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

## 2. Paths per surface (120x40 unless noted)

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

## 3. Friction log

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

## 4. Regressions (compared with iteration 2)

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
