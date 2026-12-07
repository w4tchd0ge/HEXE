# Navigation report — mouse only — iter-02

Merged from three testers (groups A/B/C), each a fresh agent on its own harness session. Parts kept in `parts/`.

---

## Group A

## Navigation report: mouse only, group A (session msA2, iteration 2)

I sent no key events. Requests from outside the app (curl through the proxy, and a local `python -m http.server` serving a 1.1 MiB text file and a corrupt PNG) were used only to set up preconditions: held request and response, truncated body, failed render. `+ext` marks those paths.
Action counts are mouse events (click, dclick, drag, scroll) from a fresh launch at 120x40, unless a note says otherwise. In the 80x24 column, `—` means the surface needs ≥150 columns, and "not tried" means I did not replay it.

### 1. Summary table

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

### 2. Paths per surface (coordinates at 120x40 unless noted)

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

### 3. Friction log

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

### 4. Regressions (compared with iteration 1)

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


---

## Group B

## Nav report: mouse-only, group B (session msB2, iteration 2)

Sections: Map lens (Target), Findings lens, Signals lens (Oracle, Canary), Jobs lens (tools + scans), Dashboard, Extensions and plugin tabs.
120x40 first, then an 80x24 pass. No key events were sent. No nmap/ffuf/nxc/sslscan/subfinder on PATH, no D-Bus session (no keychain).

Notation: `L` = click the lens chip at col 3 row 0 (`Traffic ▾`, now drawn as a reverse-video chip with `▾`). It opens the ` Go to ` list. `Go X` = click that row (rows at 120x40: Traffic 3, Map 5, Findings 6, Signals 7, Jobs 8, Recast 11, Dashboard 15, Extensions 16, Settings 17, `◇ Hosts seen` 18 once plugins are loaded). Counts are actions from a fresh launch.
Way back is `L` + `Go to Traffic` (2 clicks) from every lens and from the plugin tab, unless noted. Dialogs close with `[ Cancel ]`/`[ Close ]`. Menus close when you click outside them.

### 1. Summary table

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

### 2. Path per surface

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

### 3. Friction log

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

### 4. Regressions (compared with `ux-loop/iter-01/parts/nav-report-mouse.B.md`)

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


---

## Group C

## Navigation report: mouse-only, group C (Apprentice, Recast, Ritual, Insertion points and Quick Cast, Transmuter, Comparer), iter-02

Session `msC2`. Size is 120x40 unless noted. `start` means the example project (`--example`). No key events were sent. Action counts are the clicks, drags, wheel events and waits after `start`, counted the same way as in iter-01.

Abbreviations used in the paths:
- **LC** = `click 2 0`, the lens chip (`Traffic ▾`, `Recast ▾`, …) at the left of the context line. It opens the Go-to menu.
- **GT X** = click the "Go to X" row in that menu: Traffic `10 3`, Map `10 5`, Apprentice `10 9`, Recast `10 11`, Ritual `10 12`, Transmuter `10 13`, Comparer `10 14`. The rows are the same at 80x24.
- **PAL** = click `^P palette` in the status-line hints (`99 39` in a lens view).
- **SEND-R** = `click 20 7 right` on Traffic row #6, then `click 25 9` (Send to Recast). **SEND-I** = the same right-click, then `click 25 10` (Send to Ritual).
- **NOEX** = `start --no-example`, `click 30 5` (Temporary project), `click 62 23` ([ Keep lens ]).

Way back to the start view: **LC, then GT Traffic (2 clicks)**, from every lens and tool unless the row says otherwise.

Counts (95 ids): **yes 62 · partial 8 · no 15 · n/a 10**.

### 1. Summary table

| id | reached | actions | discovery | way back | 80x24 ok |
|---|---|---|---|---|---|
| apprentice-window | yes | 3 (LC, GT Apprentice, status hint `M-Sh-A window`) | visible hint | yes, click outside + 2 | yes (as sheet) |
| apprentice-sheet | yes (80x24) | 3 (LC, GT, hint `42 23`) | visible hint | yes, click above the sheet + 2 | yes |
| apprentice-window-off | yes | 3 | visible hint | yes, 3 | yes |
| apprentice-window-connected | partial (no client: "waiting for an MCP client") | 6 (NOEX, LC, GT, hint, [ Start ]) | visible ([ Start ]) | yes, 3 | not tried |
| apprentice-window-halted | yes (by accident, F-MC-02) | 8 (connected path + wait + status hint `Sh-F9 halt`) | visible hint | yes, 3 | not tried |
| apprentice-window-tier2 | partial (no pending card) | 9 (NOEX, LC, GT, wait, PAL, wheel ×10, click row) | palette | yes, 3 | not tried |
| apprentice-card-recipe | n/a | – | needs an MCP client handing work back | – | – |
| apprentice-card-note | n/a | – | needs an MCP client | – | – |
| apprentice-card-send | n/a | – | needs an MCP client at Tier 2 | – | – |
| apprentice-card-refusal | n/a | – | needs an MCP client | – | – |
| apprentice-about-menu | no | 3 strategies (left/right click on `about`, palette "What the question is about") | – | – | – |
| apprentice-thread-switcher | n/a | – | needs the local model driver | – | – |
| apprentice-prompt-states | n/a | – | needs a local model | – | – |
| apprentice-remote-consent | n/a | – | needs a remote model | – | – |
| apprentice-tier2-confirm | no | palette "Start (Tier 2)" started Tier 2 with no confirm (F-MC-03) | – | – | – |
| apprentice-import-recipe | n/a | – | needs a recipe card | – | – |
| tier3-run-panel | partial (opens; Tier 3 off, no model) | 9 (LC, GT, wait, PAL, wheel ×2, click row) | palette | yes, status hint `Esc hide` only (F-MC-04) | not tried |
| tier3-approvals | partial (empty state `nothing waiting`) | 9 (palette row "Tier 3 run: approvals"; tabs are now clickable too) | palette | yes, `Esc hide` hint | not tried |
| apprentice-lens | yes | 2 | Go-to menu | yes, 2 | yes |
| apprentice-inbox | yes | 2 | default view | yes, 2 | yes |
| apprentice-thread | yes | 3 | visible view word | yes, 2 | yes (via `▾` dropdown, F-MC-05) |
| apprentice-activity | yes | 3 | visible view word | yes, 2 | yes |
| apprentice-cage | yes | 3 | visible view word | yes, 2 | yes (via `activity ▾` dropdown) |
| apprentice-memory | yes | 3 | visible view word | yes, 2 | not tried |
| apprentice-memory-proposal | n/a | – | needs memory written by the agent | – | – |
| apprentice-memory-confirms | yes (`Wipe Apprentice memory`) | 9 (NOEX, LC, GT, wait, PAL, wheel, click row) | palette | yes, [ Cancel ] | not tried |
| apprentice-delete-handoffs | yes | 9 (palette "Delete finished handoffs") | palette | yes, [ Cancel ] | not tried |
| recast | yes | 2 | Go-to menu | yes, 2 | yes |
| recast-empty | yes | 2 | Go-to menu | yes, 2 | yes |
| recast-request | yes | 4 (SEND-R, LC, GT) | trial (right-click a row) | yes, 2 | yes |
| recast-response | yes | 5 (+ [ Cast ]) | visible button | yes, 2 | yes |
| recast-stacked | yes | resize to 72 cols | layout | yes, 2 | n/a (<80) |
| recast-in-flight | no | a cast takes 0 ms; the state can't be seen | – | – | – |
| recast-error | no | text-input-required ([ + New ] then [ Cast ] asks to type a target) | – | – | – |
| recast-attempts | yes | 6 (second [ Cast ]) | visible | yes, 2 | yes |
| recast-change-marks | yes | 11 (Cast Settings, drag, sel, Transmute…, pick, Apply, one more click to redraw) | trial | yes, 2 | not tried |
| recast-length-warning | partial | 4 (only `auto length` in the rule; a mismatch needs typing) | visible | yes, 2 | yes |
| recast-withheld-vars | no | text-input-required (`{{var}}`) | – | – | – |
| recast-hook-note | no | hooks are not set up; not attempted | – | – | – |
| recast-rename | yes | 6 (4 + right-click the item, Rename tab) | trial (right-click) | yes, [ Cancel ] + 2 | yes |
| recast-close-confirm | yes | 12 (change-marks path + right-click item + Close tab) | trial | yes, [ Cancel ] + 2 | not tried |
| recast-tab-menu | yes | 5 (4 + `click 12 0 right`) | trial (right-click) | yes, click outside + 2 | yes |
| recast-template-picker | no | Map › service right-click › Run ▸ lists only ffuf rows; no picker found | – | – | – |
| recast-follow-redirect | partial | 5 (right-click #4 POST /login, Send to Recast, LC, GT, [ Cast ]): `[ Follow redirect ]` button, follows at once, no modal | visible button | yes, 2 | not tried |
| cast-settings | yes | 5 | visible button | yes, 2 | yes |
| cast-settings-options | yes | 6 (`opts`) | visible | yes, 2 | not tried |
| cast-settings-selection | yes | 7 (drag in the request, `sel`) | visible | yes, 2 | not tried |
| cast-edit-decoded | yes | 8 | visible button | yes, [ Cancel ] | not tried |
| cast-transmute-selection | yes | 8 | visible button | yes, [ Cancel ] | not tried |
| recast-group-dialog | yes | 5 ([ Group… ]) | visible button | yes, [ Cancel ] | yes |
| recast-group-bar | yes | 6 ([ Add ]) | visible | yes, 2 | yes ([ + New ] drops off) |
| recast-cast-group-confirm | no | [ Cast group ] sent at once (attempt `1 200`), no confirm | – | – | – |
| recast-group-delete | yes | 9 (chip `▾`, Group…, [ Delete group ]) | visible | yes, [ Cancel ] ×2 | not tried |
| recast-not-sent | no | needs a failing group | – | – | – |
| recast-bench-menu | yes (≥150 cols) | 6 (SEND-R…, resize 160, right-click the bench item) | trial | yes, click outside | n/a |
| recast-marked-menu | no | Mode › `Mark rows` closes the menu and changes nothing (F-MC-10) | – | – | – |
| ritual | yes | 2 (4 with a template: SEND-I, LC, GT Ritual) | Go-to menu | yes, 2 | yes |
| ritual-template | yes | 4 | trial (right-click) | yes, 2 | yes |
| ritual-positions | yes | 5 ([Auto §]) | visible | yes, 2 | yes |
| ritual-payloads | yes | 6 (`Payloads`) | visible tab | yes, 2 | yes |
| ritual-oracle-payloads | yes | 11 (6 double-clicks on the Type `›`) | trial-and-error (F-MC-07) | yes; the field leaves Oracle with another double-click | not tried |
| ritual-options | yes | 6 | visible tab | yes, 2 | yes |
| ritual-out-of-scope | no | every example target is in scope; scope editing is outside my group | – | – | – |
| ritual-results | yes | 10 ([Auto §], Payloads, dclick ×2 to Numbers, Options, ▶ Start) | visible | yes, 2 | yes |
| ritual-results-menu | yes | 11 (right-click a row) | trial | yes, click outside | not tried |
| ritual-results-marked | yes | 12 (Mark as A) | menu | yes, 2 | not tried |
| ritual-quick-cast-results | yes | 10 (insertion path, New Cast…, [ Run ]) | menu | yes, 2 | yes |
| insertion-mode | yes | 7 (SEND-R, LC, GT, wait for toast, `F8 mode`, Insertion points) | visible hint | yes, `Esc leave` hint, then 2 | yes, via Space menu › scan points (no `F8 mode` hint at 80 cols) |
| insertion-dropdown | yes | 8 (click a candidate) | trial | yes, click outside (stays in the mode) | yes |
| insertion-no-checks | no | 6 points tried, each had ≥1 check | – | – | – |
| quick-cast-menu | yes | 7 (SEND-R, LC, GT, drag, right-click, Quick Cast…) | menu | yes, click outside | not tried |
| quick-cast-new | yes | 9 | menu | yes, [ Cancel ] | yes |
| quick-cast-from-file | partial | 9: opens; the File field needs typing (text-input-required) | menu | yes, [ Cancel ] | not tried |
| quick-cast-proposed | n/a | – | needs an Apprentice proposal | – | – |
| quick-cast-overwrite | yes | ~19 (New Cast › Save `config` › Run, then repeat) | trial | yes, [ Cancel ] | not tried |
| transmuter | yes | 2 | Go-to menu | yes, 2 | yes |
| transmuter-jwt | no | no JWT in the example traffic; needs typing (text-input-required) | – | – | – |
| transmuter-decode-picker | yes | 7 (Traffic row 7, drag cookie, right-click, Send to Transmuter, LC, GT, `Decode as ▾`) | visible | yes, 2 | not tried |
| transmuter-panel-menu | yes | 9 (+ Base64 decode, right-click Output 1) | trial (right-click) | yes, click outside | not tried |
| recipe-view | yes | 3 (`recipe` in the context line) | visible | yes, 2 | yes |
| recipe-add-operation | yes | 3 at 120 (Operations pane); 5 at 80x24 (right-click › Add step…) | visible / trial | yes | yes |
| recipe-step-menu | yes | 5 (recipe, dclick an operation, right-click the step) | trial (right-click) | yes, click outside | not tried |
| recipe-suggest | yes | 5 (right-click empty recipe area › Suggest recipe…) | trial | yes, [ Close ] | not tried |
| recipe-open | yes | 5 (menu Open…) | trial | yes, [ Cancel ] | not tried |
| recipe-save-as | yes | 6 (needs a step; greyed `empty recipe` otherwise) | trial | yes, [ Cancel ] | not tried |
| recipe-details | yes | 5 | trial | yes, [ Cancel ] | not tried |
| recipe-share | no | menu Share… only toasts `✓ Share string copied` | – | – | – |
| recipe-export | yes | 6 | trial | yes, [ Cancel ] | not tried |
| recipe-import | yes | 5 | trial | yes, [ Cancel ] | not tried |
| recipe-hmac-key | partial | ~10 (wheel the operations list to HMAC, dclick): inline `Key hex ▾` field, no modal, needs typing | trial | yes | not tried |
| recipe-failed | no | recipe Input can't be filled by mouse (text-input-required) | – | – | – |
| comparer | yes | 2 | Go-to menu | yes, 2 | yes |
| comparer-list-menu | yes | 7 | trial (right-click) | yes, click outside | not tried |
| comparer-diff-menu | yes | 8 (Words, right-click the diff) | trial | yes, click outside | not tried |
| comparer-stacked | yes | resize to 70 cols | layout | yes | n/a |

### 2. Path per surface (exact, from a fresh launch)

#### Apprentice
- **lens / views:** LC, GT Apprentice. Views: `click 22 0` thread, `30 0` activity, `40 0` cage, `46 0` memory. The current view now has its own background chip (bold, bg #444444).
- **window:** LC, GT Apprentice, `click 37 39` (status hint `M-Sh-A window`) → `┏ Apprentice ━━ off · local ━┓`. In iter-01 this hint did nothing.
- **sheet (80x24):** LC, `click 10 9`, `click 42 23` → `━ Apprentice ━━ off · local ━` above the status line. `click 30 5` hides it.
- **about-menu (not reached):** `click 55 20`, `click 70 20 right`, `click 102 39` (`M-; menu`, opened the Space menu, no about row), then Space › palette › wheel down 10 › `click 50 17` "What the question is about": the palette closed, the window stayed, no menu.
- **Tier 2 / halted / connected (`--no-example`):**
  1. NOEX, LC, GT Apprentice, `wait 6`, `click 99 39` (PAL), `scroll 50 12 down --count 10`, `click 50 10` ("Start the Apprentice (Tier 2, scope-caged send)", one click runs it now) → `Tier 2 scope-caged send · local`, `waiting for an MCP client`. No confirm.
  2. `wait 6`, `click 99 39` intending PAL → the hint at that spot was now `Sh-F9 halt`; the window shows `Halted at 13:46:37.` (F-MC-02).
  3. `click 56 27` ([ Start ]) → `Tier 1 read-only · local`, `> waiting for an MCP client · listening on 127.0.0.1:8072`.
- **Tier 3:** click outside the window, PAL, `scroll 50 12 down --count 30`, `scroll … up --count 18`, `scroll … down --count 6`, `click 50 17` (Tier 3 run: approvals) → `┏ Apprentice · Tier 3 run`, `nothing waiting · sends that need you appear here`. `click 54 16` (Run tab) switched to `Goals`. `click 20 20` (outside) did nothing; `click 113 39` (`Esc hide`) closed it.
- **memory confirm / delete handoffs:** PAL, wheel to "Wipe Apprentice memory" (`click 50 9`) → `┏ Wipe Apprentice memory`, [ Cancel ] `66 22`. PAL, wheel down 10, `click 50 11` → `┏ Delete finished handoffs`, [ Cancel ].

#### Recast
- **request / response / attempts:** SEND-R, LC, GT Recast, `click 3 1` ([ Cast ]) → `attempts 1 200`. Repeated `click 4 1` five times: every click cast (`attempts 1 200 … 5 200`).
- **tab menu / rename / close:** `click 12 0 right` → menu (Rename, Restore automatic tit…, Duplicate, Close, Close other, Reopen, New tab); the rows don't move with a selection any more. Rename `click 20 1`; Close `click 20 4`. An unedited tab closes without asking; an edited one gives `┏ Close tab?` `Recast #1 has unsent edits`.
- **Cast Settings:** `click 100 1`; `opts` `click 115 22`; drag `33 10 56 10` then `sel` `click 99 22` → `▸ base64-decode {"theme":"light"}`; [ Edit decoded ] `click 84 28` → `┏ Edit decoded`; [ Transmute… ] `click 100 27` → `┏ Transmute selection`, `click 30 19` (base64-encode), [ Apply ] `click 26 26`.
- **change marks:** after Apply the rule shows `•` but the gutter shows no `▎` until another click (`click 30 30` → `  6▎Cookie:`).
- **group:** `click 82 1` [ Group… ] → `┏ Group`, `click 49 21` [ Add ] → `[ Cast ]  [ Cast group ]  group Group 1 · 1 of 1 ▾`. `click 15 1` cast at once. `click 40 1` (chip) → mode menu + Group…; `click 20 10` → full dialog; `click 56 23` [ Delete group ] → `┏ Delete group?`.
- **follow redirect:** `click 20 5 right`, `click 25 9`, LC, GT, `click 3 1` → `attempts 1 302`, `[ Follow redirect ]`; `click 18 1` follows at once (request becomes `GET /account`, `▎` marks shown at once here).
- **new / error:** `click 113 1` [ + New ] → `to not set · Ctrl+L or click to set it`; `click 3 1` → `to https://`, `Set the target first · Enter sets it`.
- **stacked:** `resize 72 30`: Request rows 3–15, Response rows 16–28.
- **bench:** `resize 160 40`, `click 6 11 right` → `Add to group…  Ctrl+F5`.
- **Mark rows (not reached):** `click 85 39` (`F8 mode`) → `┏ Mode`, `click 50 15` (Mark rows) → menu closes, status back to `Recast › Request`, nothing marked. Clicking a bench item moves focus to the Request editor.
- **template picker (not reached):** LC, GT Map, `click 15 3 right` (9004 http) → Run ▸ shows only `ffuf: common paths / raft-small directories  not installed`.

#### Ritual
1. SEND-I, LC, GT Ritual → `Ritual ▾ 1 GET /search?q=hexe&sort…`, `no positions`.
2. `click 98 5` [Auto §] → `Template · 6 §`, six positions.
3. `click 14 1` Payloads. Type field: single clicks on `‹`/`›`/the label only select the row (`▸Type`). `dclick 30 5` → `Wordlist file`, `dclick 32 5` → `Numbers` → `Case modification` → `Character blocks` → `Null payloads` → `Oracle payloads` (✗ Oracle is off). `dclick 16 5` (`‹`) on Oracle → `Simple list`; on Wordlist file → `Numbers` (forward).
4. `click 24 1` Options; `click 112 1` ▶ Start → `Results 60`, `29 outliers`.
5. `click 10 7 right` → row menu; `click 20 20` Mark as A → `Results · 1 marked`, row `A`.

#### Insertion points and Quick Cast
1. SEND-R, LC, GT Recast, `wait 5` (the toast hides `F8 mode`), `click 57 39` (`F8 mode`), `click 40 14` Insertion points → status `INSERTION  1/9 path.segment`, candidates underlined, legend on row 38.
2. `click 19 3` → `┏ param.value · 11 checks match`.
3. `click 25 13` New Cast… → `┏ New Cast → 127.0.0.1:9004`; `click 49 21` Save → `config`; `click 52 26` [ Run ] → `Ritual ▾ 1 Quick Cast: New Cast`, 256 results, Δ column.
4. Again: LC, GT Recast, F8 mode, Insertion points, `click 19 3`, `click 25 14` (New Cast… moved one row down after the saved Cast was added), Save `config`, [ Run ] → `┏ Overwrite the saved Cast?`.
5. From file: dropdown `click 25 13` → `┏ Quick Cast from file → 127.0.0.1:9004` (File needs typing).
6. Quick Cast menu: `click 112 39` (`Esc leave`), `drag 18 3 22 3`, `click 19 3 right`, `click 25 16` Quick Cast… → `┏ Quick Cast · 4 bytes: hexe → 127.0.0.1:9004`.
7. No-checks attempts: `20 7` header.value:standard (8), `20 10` / `40 10` cookie.value (8), `20 5` (8), `10 3` path.segment (4), `12 4` header:Host (1). A click outside (`30 32`) closed the dropdown and kept the mode every time.

#### Transmuter
- **Panels:** `click 20 8` (Traffic row 7), `drag 91 7 115 7`, `click 94 7 right`, `click 85 11` (Send to Transmuter), LC, GT Transmuter → `Input · 24 B`. `click 15 2` Decode as ▾, `click 18 10` Base64 decode → `Output 1 · Base64 decode · 17 B`. `click 20 24 right` → panel menu.
- **Recipe:** `click 24 0` → `Operations · 146`, `Recipe · 0 steps`, Input `No input yet` (the panels input is not carried over). Single clicks on `Upper case` did nothing; `dclick 5 5` added the step. `click 20 15 right` → step menu. `click 20 25 right` → recipe menu (Add step…, Suggest recipe…, New, Open…, Save, Save as…, Details…, Share…, Import…, Export…). Share… → toast `✓ Share string copied`.
- **HMAC:** wheel the operations list down past the end, back up 25 → `HMAC  key`; `dclick 5 5` → step `? HMAC fill in`, `Key hex ▾`, `1 to fill in`.

#### Comparer
1. `click 20 7 right`, `click 25 13` (Send to Comparer (response)).
2. `click 20 21 right` (menu opens at row 12 this time), `click 25 25`.
3. LC, GT Comparer, `click 12 13` (Words) → `◂ 1/8 ▸`.
4. `click 10 2 right` → `┏ request #6` item menu; `click 20 20 right` → diff menu.
5. `resize 70 24` → lists stacked above the diffs.

#### 80x24 pass
Replayed: Apprentice lens + sheet + views; SEND-R, Recast, [ Cast ], Cast Settings, Group…, [ Add ], tab menu; insertion via Space menu › `scan points` (`click 76 23`, `click 26 12`), dropdown, New Cast…, [ Run ]; Ritual tabs; Transmuter recipe + Add step…; Comparer. Everything reached at 120x40 in that list was reachable. Changes are F-MC-05, F-MC-11, F-MC-15 and F-MC-16.

### 3. Friction log

- **F-MC-01** `dead-end`
  - Snapshot: `┃ about  no selection attached ┃`
  - Expected: a click on `about` opens the about menu. Left click, right click and the palette row "What the question is about" do nothing visible.
- **F-MC-02** `inconsistent-binding`
  - Snapshot: `39 | Apprentice │ … │ ◆ temporary   z open · M-; menu · Sh-F9 halt · Esc hide`
  - Expected: `^P palette` where it is in every lens (col ~99). In the window's status line that spot is `Sh-F9 halt`, so a click meant for the palette halted the Apprentice (`Halted at 13:46:37.`). The window's hints have no palette entry.
- **F-MC-03** `dead-end`
  - Snapshot: `┏ Apprentice ━━ Tier 2 scope-caged send · local ━┓`
  - Expected: `Start the Apprentice at Tier 2?` first. The palette row started Tier 2 at once.
- **F-MC-04** `modal-trap`
  - Snapshot: `┏ Apprentice · Tier 3 run ━━┓ … [ Start ]  [ Goal ]`
  - A click outside the panel does nothing; the only mouse exit is the status hint `Esc hide`. The panel has no close button.
- **F-MC-05** `layout-break`
  - Snapshot (80x24): `0 | Apprentice ▾ activity ▾   / filter…   observer off · example project`
  - The view words `inbox thread activity cage memory` are shown in some views and folded into `activity ▾` in others, so the same column hits a view word or the filter depending on the current view.
- **F-MC-06** `focus-unclear`
  - Snapshot: `10 |  6 Cookie: sid=demo-0001; prefs=eySjBhR1Z0WlNJNklteHBaMmgwS│`
  - After Transmute… › [ Apply ] the gutter `▎` change mark appears only after the next click elsewhere (`  6▎Cookie:`).
- **F-MC-07** `hidden-affordance`
  - Snapshot: ` ▸Type          ‹ Wordlist file ›`
  - Expected: a single click on `›` steps the type. Single clicks on `‹`, `›` or the label only select the row; only a double-click steps. `‹` also steps forward (Wordlist file → Numbers), not back.
- **F-MC-08** `dead-end`
  - Snapshot: `[ Cast ]  [ Cast group ]  group Group 1 · 1 of 1 ▾` → `attempts 1 200`
  - Expected: `┏ Cast group?`. [ Cast group ] sent at once.
- **F-MC-09** `dead-end`
  - Snapshot: `[ Cast ]  [ Follow redirect ]`
  - Expected: `┏ Follow redirect?`. The button follows at once (Cast Settings › opts says "one hop per click, scope checked").
- **F-MC-10** `no-mouse-path`
  - Snapshot: `┃  Mark rows          pick several, act on all ┃` → `39 | Recast › Request │ …`
  - Clicking Mark rows closes the Mode menu; no mode name in the status line, nothing marked, no marker on bench items.
- **F-MC-11** `hidden-affordance`
  - Snapshot (80x24): `23 | Recast › Group 1 · 1 of 1 │ Intercept off  ^Space cast · ^P palette · M-; menu`
  - `F8 mode` is not in the status line at 80 cols; insertion mode is only reachable through `M-; menu` › `scan points`. At 120 cols the `F8 mode` hint is hidden for ~5 s after each toast and moves when the focused pane changes (col 57 vs 56).
- **F-MC-12** `text-input-required`
  - Snapshot: `0 | Recast ▾ 1 POST /login  2 New request  to https://` / `Set the target first · Enter sets it`
  - The error state, `{{var}}` notice, Quick Cast from file, JWT view and recipe failure all need typed text.
- **F-MC-13** `text-input-required`
  - Snapshot: `─ Input ─── No input yet · Type or paste here`
  - Send to Transmuter fills only the panels Input; the recipe view's Input stays empty, so a recipe can't be run by mouse.
- **F-MC-14** `dead-end`
  - Snapshot: `39 | Transmuter │ …   ✓ Share string copied`
  - Expected: `┏ Share <name>`. Share… (menu) and `share` (context line) only copy.
- **F-MC-15** `hidden-affordance`
  - Snapshot (80x24): the recipe menu opened upward (`┏` at row 10) when right-clicking row 18, so the row I expected to be `Add step…` was `Suggest recipe…`, which toasted `Nothing to examine · the Input is empty`.
  - Context menus open at the click when there is room and shift when there isn't, so row positions are not stable between clicks (also the Traffic row menu: row 0 for row #6, row 12 for row #20).
- **F-MC-16** `layout-break`
  - Snapshot (70x24): `Compare: Words  Bytes    ◂  1/8  ▸  Modified    Text  Hex`
  - The toolbar shows `Modified` twice at 120 cols (`… ▸  Modified    Text  Hex    Modified  Removed  Added`); at narrow widths the legend (`Modified Removed Added`) is cut off.
- **F-MC-17** `inconsistent-binding`
  - Snapshot: `┏ request #6 ━━┓ … Show in Traffic`
  - The item menu for a response item (`#1 890 B 200 OK Proxy #6 · response`) is titled `request #6`.
- **F-MC-18** `layout-break`
  - Snapshot: `┃Deletes every handoff that no longer needs you, and the…┃` / `┃  Restore automatic tit…  not named by the Apprentice ┃` / `┃/tmp/hexe-harness-msC2-…/config/casts/new-cast.t…┃`
  - Dialog and menu text is truncated with `…` in Delete finished handoffs, the Recast tab menu and Overwrite the saved Cast?.
- **F-MC-19** `focus-unclear (colour-only)`
  - Snapshot: `4 |  1 GET /search?q=hexe&sort=name&page=1 HTTP/1.1` (full attributes: `search`, `hexe`, `name`, `1` on bg #5f0000)
  - Ritual positions in the template are a dark-red background only; no `§` characters.
- **F-MC-20** `hidden-affordance`
  - Snapshot: `┃▸ Upper case ┃` after two single clicks, still `Recipe · 0 steps`
  - Adding an operation from the Operations pane needs a double-click; the pane footer says `Enter add · Esc back`, which gives no mouse hint.

### 4. Regressions (compared with `ux-loop/iter-01/parts/nav-report-mouse.C.md`)

Worse:
- **ritual-payloads / ritual-oracle-payloads:** in iter-01 single clicks on `›` stepped the type (with drops). Now single clicks do nothing and only a double-click steps, which a user wouldn't guess (F-MC-07).
- **apprentice-window-halted:** reached by accident. The window's status line now puts `Sh-F9 halt` where `^P palette` sits in the lens, so a habitual palette click halts the Apprentice (F-MC-02).
- **recipe-add-operation (120 cols):** iter-01 was click to select, click again to add; now two single clicks do nothing and a double-click is needed (F-MC-20). Same count, harder to find.

Better:
- **apprentice-window:** the `M-Sh-A window` status hint is now clickable (4 → 3 actions, no palette needed). Same for the sheet at 80x24.
- **Command palette:** one click runs a row; no more re-scroll mis-hits (iter-01 F-MC-02).
- **recast-attempts:** repeated clicks on [ Cast ] each cast; none dropped (iter-01 F-MC-01).
- **recast-tab-menu:** rows no longer shift with a Pivot section when text is selected (iter-01 F-MC-11).
- **tier3-run-panel / tier3-approvals:** tabs are clickable; approvals reached as partial (was no).
- **apprentice-memory-confirms, apprentice-delete-handoffs:** reachable from the palette with no data (were n/a).
- **apprentice-lens views:** the current view has a background chip (was colour-only, iter-01 F-MC-08).
- **insertion-mode:** candidates are underlined and the hot one has a background (iter-01 F-MC-20); clicking outside the dropdown always keeps the mode (iter-01 F-MC-21).
- **ritual-oracle-payloads:** no longer a trap; the selector wraps from Oracle back to Simple list.
- **cast-settings:** the active tab (`sel`) has a background chip.
- **recast at 80x24:** `[ + New ]` fits on the bar without a group; at 72 cols stacked Recast gives Request and Response about equal rows (iter-01 F-MC-30).
- **Context menus from Traffic:** the Send to … rows sit at stable positions for a given row.
