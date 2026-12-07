# Navigation report: mouse only, group A (session msA2, iteration 2)

I sent no key events. Requests from outside the app (curl through the proxy, and a local `python -m http.server` serving a 1.1 MiB text file and a corrupt PNG) were used only to set up preconditions: held request and response, truncated body, failed render. `+ext` marks those paths.
Action counts are mouse events (click, dclick, drag, scroll) from a fresh launch at 120x40, unless a note says otherwise. In the 80x24 column, `—` means the surface needs ≥150 columns, and "not tried" means I did not replay it.

## 1. Summary table

| id | reached | actions | discovery | way back (actions) | 80x24 ok |
|---|---|---|---|---|---|
| context-line | yes | 0 | visible | n/a | yes (shows chips `static scope`; the example at 120 shows none) |
| status-line | yes | 0 | visible | n/a | yes (fewer hints: no `^G`/`F8` until a row is clicked) |
| rail | yes (160 cols) | 0 | visible | n/a | — |
| rail-bench | yes (160 cols) | 0 | visible | n/a | — |
| toast | yes | 3 (Space, `copy as…`, `Copy as curl command`) | Space menu | auto | yes |
| too-small | yes | 1 (resize 50x14) | n/a | resize | n/a |
| lens-default-note | yes | 1 (`--no-example`, click `Temporary project`) | visible | yes, 1 (`[ Keep lens ]`) | not tried |
| startup-open-project | yes | 0 | visible | – | yes |
| walkthrough-authorized | yes | 1 | visible | continues | yes |
| terminal-choice | yes | 2 | visible | continues | yes (no row marked `(detected)`; `Other (best guess)`) |
| colours-choice | yes | 3 | visible | continues | yes |
| tutorial-question | yes | 4 | visible | continues | yes |
| walkthrough-certificate | yes | 6 | visible | continues | yes |
| walkthrough-proxy | yes | 7 | visible | continues | yes |
| walkthrough-check | yes | 8 | visible | yes, 1 (`[ Done ]`) | yes |
| command-palette | yes | 1 (`^P palette` hint) | visible hint | yes, 1 (click outside) | yes |
| help-overlay | yes | 2 (Space, `? keys`) | Space menu | yes, 1 (outside or `Esc close` hint) | yes (full width; closes by `Esc close` hint) |
| go-menu | yes | 1 (`^G go to` hint) | visible hint | yes, 1 (`Esc close` hint or outside) | yes, 2 (no `^G` hint until a row is clicked) |
| mode-menu | yes | 1 (`F8 mode` hint) | visible hint | yes, 1 | yes, 2 (Space › `modes…`) |
| space-menu | yes | 1 | visible hint | yes, 1 (`Esc close` hint) | yes |
| space-menu-act-marked | yes | 5 (F8, Mark rows, 2 rows, `M-; menu`) | visible hints | yes, 2 (`Esc close`, `Esc leave`) | yes, 6 (Space › modes… path) |
| go-to-id-prompt | yes (text-input-required to use) | 2 | Space menu | yes, 1 (click list) | not tried |
| quit-dialog | yes | 2 (Space, `quit`) | Space menu | yes, 1 (`[ Cancel ]`) | yes |
| context-menu-editor | yes | 2 (drag in editor, right-click) | trial-and-error | yes, 1 | not tried |
| context-menu-convert-sub | yes (editable editor only) | 6 +ext (`^G`, Held, `[ Intercept is off ]`, drag, right-click, `Convert selection`) | context menu | yes, 1 | not tried |
| pivot-menu-section | yes | 1 (right-click row) | trial-and-error | yes, 1 | yes |
| pivot-popup | yes | 1 (right-click row) or 3 (Space, `. pivot`) | Space menu | yes, 1 | not tried |
| copy-as-menu | yes | 2 (Space, `copy as…`) | Space menu | yes, 1 | not tried |
| recipe-apply-menu | yes | 4 (drag, right-click, `Selection ▸`, `Transmute with recipe…`) | context menu | yes, 1 | not tried |
| recipe-preview | yes | 5 | context menu | yes, 1 (`[ Close ]`) | not tried |
| pipe-to-shell-prompt | yes (text-input-required) | 4 | context menu | yes, 1 (`Esc cancel` hint) | not tried |
| variables-view | yes | 2 (Space, `variables…`) | Space menu | yes, 1 (`[ Close ]`) | not tried |
| set-variable-prompt | yes (text-input-required) | 4 | context menu | yes, 1 (`Esc cancel` hint) | not tried |
| hooks-menu | yes | 2 (Space, `hooks…`) | Space menu | yes, 1 (outside) | not tried |
| entity-tags-dialog | yes (text-input-required to add) | 4 (`^G`, Map, right-click host, `Tags…`) | trial-and-error | yes, 1 (`[ Done ]`) | not tried |
| entity-note-dialog | yes (text-input-required) | 4 | trial-and-error | yes, 1 (`[ Cancel ]`) | not tried |
| scry-side-by-side | yes | 4 (Space, `mark response as A`, click row, `^F12 compare` hint) | Space menu | yes, 1 (outside) | not tried |
| scry-unified | yes | 5 (+ `Unified`) | visible toggle | yes, 1 | not tried |
| scry-identical | yes | 6 (row 10, Space, mark A, row 18, Space, `compare with A`) | Space menu | yes, 1 | not tried |
| project-picker-open | yes | about 252 (`^P`, about 250 wheel notches, 1 click) | palette only | yes, 1 (`Esc close` status hint) | not tried |
| project-picker-new | no (text-input-required) | – | the chooser's `New project` row and the picker's `New project… creates one` both need typing | – | – |
| project-save-as | partial | about 262 in a temporary project (`^P`, about 260 notches, click) | palette only | yes, 1 | not tried |
| project-switch-confirm | no (text-input-required) | – | – | – | – |
| close-example-confirm | yes | 2 (`^G`, `y Close example project`) | Go menu | yes, 1 (`[ Cancel ]`) | not tried |
| traffic-lens | yes | 0 | visible | – | yes |
| traffic-proxy-list | yes | 0 | visible | – | yes |
| traffic-all-list | yes | 2 (`proxy ▾`, `all`) | visible `▾` | yes, 2 | not tried |
| traffic-sockets-list | partial (empty state only) | 2 | visible `▾` | yes, 1 (click `proxy`) | not tried |
| traffic-socket-message | n/a | – | no WebSocket traffic in the example | – | – |
| traffic-filter-field | yes (text-input-required to use) | 1 | visible `/ filter…` | yes, 1 (`Esc cancel` hint) | not tried |
| traffic-chip-filters | yes at 80x24 and in a temporary project at 120; **not shown** in the example at 120 | 1 | visible chip | yes, 1 (`clear` chip) | yes |
| traffic-body-search | yes (text-input-required) | 2 (Space, `; search bodies`) | Space menu | yes, 1 (click list) | not tried |
| traffic-peek | yes (80 cols) | 2 (click row, `v peek` hint) | visible hint | yes, 1 (`v close peek`) | yes |
| traffic-exchange-preview | yes (≥100 cols) | 0 | visible | – | n/a |
| traffic-exchange-open | yes | 1 (dclick row) | guessed | **yes, 1 (`‹ back` on the context line)** | yes |
| traffic-row-menu | yes | 1 (right-click row) | guessed | yes, 1 | yes, but `▾ 4 more` hides Delete/Columns when the peek is open |
| traffic-header-menu | yes | 1 (right-click header) | trial-and-error | yes, 1 | yes (same mis-hit on `Status`) |
| traffic-crumb-menu | yes | 1 (click host crumb) | trial-and-error | yes, 1 | not tried |
| traffic-delete-confirm | yes | 2 (right-click, `Delete…`) | context menu | yes, 1 (`[ Cancel ]`) | not tried |
| traffic-comment-edit | yes (text-input-required) | 2 | context menu | yes, 1 (`Esc cancel` hint) | not tried |
| traffic-mark-rows | yes | 2 (F8, `Mark rows`) | visible hint | yes, 1 (`Esc leave`) | yes, 3 (Space › modes… › Mark rows) |
| logger-clear-confirm | yes | 4 (`proxy ▾`, `all`, right-click, `Clear the log…`) | context menu | yes, 1 (`[ Cancel ]`) | not tried |
| logger-paused | partial (`paused` chip + toast; `N left out` needs new traffic) | 4 | context menu | not tried | not tried |
| held-lens | yes | 2 (`^G`, Held) / 1 (rail at 160) | Go menu | yes, 2 (Go › Traffic) | yes (Space › Held) |
| held-off | yes | 2 | visible | yes | yes |
| held-waiting | yes | 3 (`[ Intercept is off ]`) | visible button | yes | not tried |
| held-request | yes | 3 +ext | visible | yes (`[ Forward ]`) | not tried |
| held-response | yes | 5 +ext (`[ Responses off ]`, `[ Forward ]`) | visible button | yes (`[ Forward ]`) | not tried |
| held-ws-message | n/a | – | no WebSocket in the example | – | – |
| held-editor-menu | yes | 4 +ext (right-click editor) | guessed | yes, 1 | not tried |
| held-leave-confirm | no | – | 3 strategies failed (F-MA-12) | – | – |
| message-editor | yes | 2 (dclick row, click editor) | guessed | `‹ back` | yes |
| message-brief | yes | 2 (dclick, `brief`) | visible tab word | yes, 1 (`raw`) | not tried |
| message-raw | yes | 1 (default in an opened exchange) | visible | – | yes |
| message-hex | yes | 2 | visible tab word | yes, 1 | not tried |
| message-render | yes | 2 | visible tab word | yes, 1 | not tried |
| render-states | yes (`⚠ Image failed`) | 3 +ext | visible | yes | not tried |
| message-truncated | yes | 2 +ext (dclick, click response pane) | visible `!` on the rule | yes | not tried |
| settings | yes | 2 (`^G`, Settings) | Go menu | yes (Go › Traffic) | yes |
| settings-section | yes | 3 | visible list | – | yes (Project/Files below the fold) |
| settings-readonly-sections | yes | 3 | visible | – | yes |
| settings-problems | n/a | – | a fresh config has no problems | – | – |
| settings-keymap | yes | 3 | visible | – | not tried |
| settings-wordlists | yes (text-input-required to add) | 3 | visible | – | not tried |
| settings-apprentice | yes | 3 | visible | – | not tried |
| settings-guard | yes | 3 (`^G`, Settings, click `[x]`) | trial-and-error (only `[x]` toggles) | yes, 1 (`[ Cancel ]`) | not tried |
| settings-api-key-remove | no (text-input-required) | – | – | – | – |
| settings-secret | no (text-input-required) | – | – | – | – |
| tutorial-forget-confirm | yes | 4 (`^G`, Settings, Tutorial, `[ Reset tutorial progress ]`) | visible button | yes, 1 (`[ Cancel ]` or outside) | not tried |
| tutorial-map | yes | 5 (`^G`, `k`, `Esc leave`, `^G`, `k`) | trial-and-error | yes, 1 (`[ Close ]`) | not tried |
| tutorial-callout | yes | 2 (`^G`, `k Start the tutorial`) | Go menu | yes, 1 (`Esc leave`) | **no: a one-line strip at 80x24** |
| tutorial-strip | yes (80x24) | 3 (click row, `^G`, `k`) | n/a | yes, 1 (`Esc leave`) | step text cut to `Someone browsed the Acme demo shop…` |
| tutorial-not-yet | no | – | Press/Do steps have no `[ Next ]`; no "not done yet" text appeared | – | – |
| tutorial-last | no | – | over budget: about 36 clicks reached chapter 4 of 8 | – | – |
| practice-tasks | yes | 2 (`^G`, `b Practice tasks`) | Go menu | yes, 1 (`[ Close ]`) | not tried |
| first-visit-tour | yes | 6 (`^G`, Settings, Tutorial, `full`, `^G`, Transmuter) | trial-and-error | yes, 1 (`[ OK ]`) | not tried |
| live-tip | yes | 7 (`^G`, Settings, Tutorial, `tips`, `^G`, Held, `[ Intercept is off ]`) | trial-and-error | yes, 1 (`[ OK ]`) | not tried |
| example-restart-confirm | yes (non-example project) | 6 (`Temporary project`, `[ Keep lens ]`, `^G`, Settings, Tutorial, `[ Open example project ]`) | visible button | yes, 1 (`[ Cancel ]`) | not tried |

Counts (98 ids): **yes 85, partial 3, no 7, n/a 3.** Partial: project-save-as, traffic-sockets-list, logger-paused (traffic-chip-filters is counted yes, but it is missing in the example at 120). No: project-picker-new, project-switch-confirm, settings-api-key-remove, settings-secret (all text-input-required), held-leave-confirm, tutorial-not-yet, tutorial-last. N/a: traffic-socket-message, held-ws-message, settings-problems.

## 2. Paths per surface (coordinates at 120x40 unless noted)

- **Status-line hints** (after recording ends): `Enter open` c25, `^G go to` c38, `F8 mode` c49, `^R` c59, `M-I` c71, `F9` c84, `^P palette` c96, `Space menu` c109.
  These columns shift whenever the status-left text changes: `A set · ^F12 compare` moves `^G` to c63, and after `‹ back` it sits at c45. During `Recording the example session…`, `^G` sits at c85. I clicked empty status cells several times.
- **go-menu**: `click 40 39`. Rows `Settings` at c62 r14, `k Start the tutorial` at c35 r19. **mode-menu**: `click 51 39`. **palette**: `click 97 39`. **Space**: `click 112 39`. They close through the `Esc close` status hint (`click 114 39`) or a click outside.
- **help-overlay**: `click 112 39`, then `click 79 33`. **quit-dialog**: Space, then `click 79 34`. Back: `[ Cancel ]` c62 r22.
- **mark-rows / act-marked**: `click 51 39`, `click 35 15`, `click 20 5`, `click 20 7`, `click 99 39` (`M-; menu`). This gives `Act on 2 marked`.
- **traffic-all / sockets**: `click 13 0` (`proxy ▾`), then `click 16 3` (all) or `click 16 5` (sockets). Back: `click 17 0` (`proxy`).
- **exchange-open**: `dclick 20 8`. Back: `click 11 0` (`‹ back`); it also works with the response pane focused. **brief/raw/hex**: c45/c50/c56 r1. **render**: c113 r1.
- **row menu / pivot**: `click 30 5 right`. The title is `request #4`. Rows: Related, Enrich, Send…, Copy…, Highlight/Comment/Delete, `Columns and sort…`.
- **header-menu**: `click 4 1 right` gives `✓ Sort by #`. `click 42 1 right` (on the word `Status`) gives `Sort by URL`. `click 48 1 right` gives `Sort by Status`.
- **crumb-menu**: `click 25 0`, which shows `Show column Host` and `Copy 127.0.0.1:NNNN`.
- **scry**: Space, `click 85 37` (`mark response as A`), `click 20 7`, then `click 15 39` (`^F12 compare`). `click 61 4` gives Unified.
- **selection menus**: `drag 64 2 72 2`, `click 68 2 right`, `Selection ▸` (c78 r13), then Pipe to shell… / Transmute with recipe… / Set variable….
- **project pickers**: `^P`, then `scroll 50 12 down` about 250–260 notches to the `Application:` rows at the bottom of the list. One click runs a row. Scrolling up from the top does not wrap.
- **settings-guard**: Proxy section, `click 53 4` on `[x]`. Clicks on the label (c35) or on `on` (c51) did nothing.
- **first run** (`--first-run --no-example`): `click 30 5`, `[ I understand ]` 90 31, `[ Use this ]` 25 29, `[ Use this ]` 25 26, `Live tips only` 35 18, `[ Start ]` 30 23, `[ Next ▸ ]` 92 31 ×2, `[ Done ]` 94 31. At 80x24 the same buttons work (70 21, 8 21, 8 18, 73 21, 74 21).
- **tutorial**: `[ Next ]` clicks. Press steps were done by clicking the hint they name (`? help`, `Ctrl+G go to`, `Space menu`, `Ctrl+P palette`, `v peek`), the `5xx` chip, `raw`, and the `clear` chip. The Space and palette steps only completed after I closed the overlay with `Esc back`.

## 3. Friction log

- **F-MA-01** `hidden-affordance`. In the example at 120x40, the context line shows no filter chips (`/ filter…  20 flows`). The tutorial says "Or click 5xx", and only then a `5xx` chip appears. At 80x24, at 160, and in a temporary project, `static scope` are shown.
  `0 | Traffic ▾ proxy ▾ · 127.0.0.1:9002  / filter…  20 flows │ #20 · proxy`
- **F-MA-02** `mouse-target-too-small` / `inconsistent-binding`. The status-line hints move whenever the left part changes (`A set · ^F12 compare`, `Recording…`, after `‹ back`, toasts). A remembered position lands on blank cells or on another hint.
  `39 | 18/20  A set · ^F12 compare │ Intercept off      Enter open · ^G go to · …`
- **F-MA-03** `inconsistent-binding`. A right-click on the left half of the `Status` header label opens a column menu for `Sort by URL`. The label is drawn over the Path column's hit area. This happens at 120 and at 80.
- **F-MA-04** `focus-unclear`. The column menu has no title (signature: "titled with the sorted column"). The row menu is titled `request #4`, not `Pivot · …`.
- **F-MA-05** `dead-end`. The Open project picker says `No other projects yet  New project… creates one`. Clicking it does nothing, and the palette has no `New project…` row.
- **F-MA-06** `no-mouse-path` (effectively). Open project, Recent projects and Save project as are only in the palette, at the bottom of a list of about 260 actions, about 250 wheel notches down. Wheel-up from the top does not wrap.
- **F-MA-07** `layout-break`. The Space band and the prompt bands (Pipe to shell, Set variable, Go to id) end at about column 101 at 120 cols. The pane behind still shows on the right.
  `27 |  Held  0    ritual   ; search bodies   bench   0  none'; style-src 'se`
- **F-MA-08** `hidden-affordance`. A Settings checkbox toggles only on a click on `[x]`. Clicks on the label or on the `on` word do nothing (same as iteration 1). The first-click-only-focuses behaviour is gone.
- **F-MA-09** `focus-unclear` (colour-only). The walkthrough platform tabs (`[Firefox]` normal, others accent) and the Scry `Side by side`/`Unified` toggles (background shade) show their state by colour only.
- **F-MA-10** `inconsistent-binding`. After I used `; search bodies` once, clicking `/ filter…` reopens the body search (`/ bodies: url, host or header …`), not the plain filter. The body placeholder still reads "url, host or header".
- **F-MA-11** `layout-break`. At 80x24 the tutorial is a one-line strip with the step text cut off: `22 | Someone browsed the Acme demo shop… [ Show me ]   [ Next ]  [ Back ]  [ Skip ]`. There is no chapter or leads counter. In iteration 1 the callout fitted at 80x24.
- **F-MA-12** `dead-end`. Leaving Held with a request pending never asked. I tried Go › Traffic, the `Held ▾` lens menu › Go to Traffic, and (in iteration 1) the rail. The status line keeps `Intercept on · 1 pending`.
- **F-MA-13** `no-mouse-path` (temporary). A toast still replaces most hints. At 80x24 after `Esc leave`, the status shows `Tutorial paused · Ctrl+G k continues · ^G go to` with no `Space menu` for about 3 s, so my click went into the list.
- **F-MA-14** `inconsistent-binding`. The tutorial status line shows `Esc back · Esc leave` at the same time. The Space and palette "Press" steps only complete after the overlay is closed again; the step text does not say so.
- **F-MA-15** `inconsistent-binding`. The tutorial question still has one `[ Start ]` for Full / Live tips only / No tutorial.
- **F-MA-16** naming. Classic names in lens screens:
  - `Select one in Logger` (Traffic all)
  - `Every request logged so far leaves the Logger / Proxy history…` (Clear the log)
  - `Select one in HTTP history` (empty Traffic)
  - `Requests show up in Proxy › HTTP history. Set the scope in Target` (walkthrough 4)
- **F-MA-17** `focus-unclear`. At 160 cols, the Traffic and Held context lines start with `◆ example :9000 │` and no lens name. The Held proxy reads `127.0.0.1:8080` at 160/80 but a random port at 120.
- **F-MA-18** `layout-break`. The quit dialog at 120 still cuts a line short: `The example's own proxy on 127.0.0.1:45947 will stop (t…`.
- **F-MA-19** `focus-unclear`. Settings sections show stray letter prefixes on a few rows only (`h Tutorial`, `v Tools`, `x Actions`, `z Project`) with no legend. The `•1`/`•2` marks are explained only by opening a section.
- **F-MA-20** `hidden-affordance`. After `‹ back`, the right side of the context line loses `#7 · proxy · <time>` (it shows only `│`) until another row is clicked.
- **F-MA-21** `no-mouse-path` (80x24). From a fresh start the status line has no `^G go to` (it appears only after a row click). The row menu with the peek open hides `Delete…`/`Columns and sort…` behind `▾ 4 more`.
- **F-MA-22** `hidden-affordance`. Terminal choice marks no row `(detected)`; it preselects `Other (best guess)` under `TERM=xterm-256color`.

## 4. Regressions (compared with iteration 1)

Worse:
- tutorial-callout at 80x24: it was a full callout, now a one-line strip with the step text cut (F-MA-11).
- traffic-chip-filters in the example at 120: iteration 1 clicked `static` at c56; now no chip is shown there (F-MA-01).
- project-picker-open: about 25–30 notches before, about 250 now; the palette grew, so the `Application:` rows sit at the very bottom.

Better:
- traffic-exchange-open: `‹ back` on the context line is always visible and works with any pane focused (iteration 1 F-MA-02 fixed).
- traffic-all-list / sockets: `proxy ▾` and `Traffic ▾` now show a `▾` (F-MA-01 of iteration 1 fixed). In sockets view, `proxy` still switches directly.
- mode-menu, mark-rows and act-marked at 80x24: Space › `modes…`, 2 clicks instead of about 30 palette notches.
- scry (side/unified/identical): 4–6 clicks through Space `mark response as A` / `compare with A` instead of about 24 palette notches.
- Palette rows run on one click (no re-centre first).
- Context menus keep their size while pivot rows load. `Clear the log…` and `Delete…` work on the first click (iteration 1 F-MA-05 fixed).
- Menu letters, chip state (`bold+reverse`) and the chosen accent swatch are now underlined or reversed, no longer colour-only.
- Copy gives feedback (`Copied curl command · via terminal (OSC 52)`), and hints stay visible next to that toast.
- The Settings first click on a field or button now acts, instead of only focusing the pane.
- The `#` header now opens a column menu (`✓ Sort by #`) instead of the row menu.
- During `Recording the example session…` the status line keeps `^G`, `^P` and `Space` hints.
- New: first-visit-tour, live-tip, lens-default-note and tutorial-strip are reached (all no or n/a in iteration 1). Settings is in the Go menu.
