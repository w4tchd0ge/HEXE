# Navigation report: mouse-only, group C (Apprentice, Recast, Ritual, Insertion points and Quick Cast, Transmuter, Comparer), iter-03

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

## 1. Summary table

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

## 2. Path per surface (exact, from a fresh launch)

### Apprentice
- **lens / views:** LC, GT Apprentice. Views: `click 22 0` thread, `31 0` activity, `40 0` cage, `47 0` memory, `16 0` inbox.
- **window:** LC, GT Apprentice, `click 38 39` (`M-Sh-A window`) → `┏ Apprentice ━━ off · local ━┓`. The window's status line now has `^P palette` and `M-; menu`. `click 20 10` (outside) hides it.
- **about-menu (not reached):** `click 53 20`, `click 65 20 right`, `click 110 39` (opened the Space menu; no about row), then PAL, `scroll 50 12 down --count 10`, `click 50 17` "What the question is about": palette closes, nothing opens. Repeated with the Apprentice started (`click 53 20`; PAL, wheel 14, `click 50 5`): same.
- **example project:** [ Start ] (`click 55 26`) → toast `The Apprentice is unavailable in the example project`.
- **connected / halted / Tier 2 (`--no-example`):** NOEX, LC, GT, `wait 6` (the toast `✗ Proxy not started: port in use` hides the hint), `click 62 39` (`M-Sh-A window`), `click 55 26` [ Start ] → `┏ Apprentice ━[ Halt ]━━ Tier 1 read-only · local ━┓`, `> waiting for an MCP client · listening on 127.0.0.1:8072`. `click 66 19` ([ Halt ]) → `Halted at 17:37:12.`. PAL `click 96 39`, `scroll 50 12 down --count 10`, `click 50 10` → `Tier 2 scope-caged send · local` at once, no confirm.
- **Tier 3:** PAL `click 101 39`, `scroll 50 12 down --count 30`, `scroll 50 12 up --count 14`, `click 50 17` (Tier 3 run panel) → `┏ Apprentice · Tier 3 run`, `model endpoint not configured`. `click 93 16` (Approvals) → `nothing waiting · sends that need you appear here`. `click 20 20` (outside) does nothing; `click 76 39` (`Esc hide`) closes it.
- **memory confirm / delete handoffs:** PAL, wheel down 30, up 14, `click 50 15` → `┏ Wipe Apprentice memory`, [ Cancel ] `66 22`. PAL, wheel down 10, `click 50 11` → `┏ Delete finished handoffs` (text cut with `…`), [ Cancel ] `70 22`.

### Recast
- **request / response / attempts:** SEND-R (`click 20 7 right`, `click 25 9`, `click 70 39`) → `Recast ▾ 1 GET /search`. `click 3 1` [ Cast ] → `attempts 1 200`; again → `1 200  2 200`.
- **tab menu / rename / close:** `click 12 0 right` → menu; Rename `click 20 1` → `┏ Rename tab`, [ Cancel ] `63 21`; Close `click 20 4` on an edited tab → `┏ Close tab?` `Recast #1 has unsent edits`, [ Cancel ] `66 22`.
- **Cast Settings:** `click 100 1`; `opts` `click 115 22`; `drag 33 10 56 10`, `sel` `click 99 22` → `▸ base64-decode {"theme":"light"}`; [ Edit decoded ] `click 85 28` → `┏ Edit decoded`, [ Cancel ] `40 21`; [ Transmute… ] `click 103 28` → picker; `click 30 19` (base64-encode); [ Apply ] `click 26 26`.
- **change marks:** after Apply the context line shows `•` and `draft`, the gutter has no `▎` until `click 30 30` → `  6▎Cookie:`.
- **group:** `click 82 1` → `┏ Group`; `click 49 21` [ Add ] → `[ Cast ]  [ Cast group ]  group Group 1 · 1 of 1 ▾`; `click 15 1` casts at once (`3 200`). `click 40 1` (chip) → mode list + Group…; `click 20 10` → full dialog; `click 56 23` → `┏ Delete group?`; [ Cancel ] `69 22`, [ Cancel ] `48 22`.
- **Mark rows / bench:** `click 76 39` (`F8 mode`; at that moment `F8` sat at cols 75–76) → `┏ Mode`; `click 50 15` Mark rows → status `Mark rows · 0 marked … Space mark · Enter act · a all · c clear · M-; menu · Esc leave`. At 120 cols nothing on screen can be marked; `a all` (`click 80 39`) leaves `0 marked`. `resize 160 40` → rail with `Bench ▼ Group 1 / GET /search`; `click 6 12` → `+ GET /sear…`, `1 marked`; `click 112 39` (`Enter act`) → `┏ Act on 1 marked ┓ ▸ Group 1 item…`. `click 154 39` (`Esc leave`). `click 6 12 right` → bench menu (`Cast group  Shift+F5`, …); its Cast group row casts at once.
- **new / error:** `click 113 1` [ + New ] → `to not set · Ctrl+L or click to set it`; `click 3 1` → `to https://`, `Set the target first · Enter sets it`.
- **follow redirect:** `click 20 5 right`, `click 25 9`, `click 70 39`, `click 3 1` → `attempts 1 302`, `[ Follow redirect ]`; `click 18 1` follows at once (`GET /account`, `▎` marks shown at once here).
- **template picker (not reached):** LC, GT Map, `click 15 3 right` (9001 http) → `Run ▸` (`click 20 14`) lists `ffuf: common paths / raft-small directories  not installed`. `click 70 12 right` on the node card gives the same menu.

### Ritual
1. SEND-I: `click 20 7 right`, `click 25 10`, `click 66 39` (toast `✓ Sent to Ritual #1`, no "shows it" text) → `Ritual ▾ 1 GET /search?q=hexe&sort…`, `no positions`.
2. `click 98 5` [Auto §] → `Template · 6 §`.
3. `click 14 1` Payloads. `click 42 5` (`›`) only selects the row (`▸Type`); the next `click 42 5` → `Wordlist file`; `click 16 5` (`‹`) → back to `Simple list`. Five more `›` → Numbers, Case modification, Character blocks, Null payloads, `Oracle payloads` (`✗ Oracle is off`, `Alt+Shift+C shows how to turn it on`; `click 25 10` on that line does nothing).
4. `›` ×3 → Numbers; `click 24 1` Options; `click 112 1` ▶ Start → `60/60 · finished · 29 outliers`.
5. `click 10 7 right` → row menu; `click 20 20` Mark as A → `Results · 1 marked`, row `A`.
6. Out of scope: LC, GT Map, `click 15 3 right`, `click 20 10` (Exclude from scope) → `9001 http … excluded`; LC, GT Ritual, `click 112 1` → `┏ Replace 60 results?` (`The requests stay in Proxy › HTTP history`), `click 51 21` [ Start attack ] → toast `✗ Not started · 127.0.0.1 is excluded from sc…`.

### Insertion points and Quick Cast
1. SEND-R, `click 112 39` (`M-; menu`; the toast hides `F8 mode`), `click 32 28` (`pick scan points…`) → status `INSERTION  1/9 path.segment`, legend on row 38.
2. `click 19 3` → `┏ param.value · 11 checks match`.
3. `click 25 13` New Cast… → `┏ New Cast → 127.0.0.1:9000`; `click 49 21` Save → `config`; `click 51 26` [ Run ] → `Ritual ▾ 1 Quick Cast: New Cast`, 256 results.
4. Again: LC, GT Recast, SPC, scan points, `click 19 3`, `click 25 14` (New Cast… moved down one row after the saved Cast was added), Save, [ Run ] → `┏ Overwrite the saved Cast?` (path cut with `…`).
5. From file: dropdown `click 25 13` → `┏ Quick Cast from file → 127.0.0.1:9000` (File needs typing).
6. A click on request text that is not a candidate (`click 30 9`, Proxy-Connection) leaves the mode silently; a click in the response pane (`click 100 30`) keeps it (F-MC-11). Re-entering by `F8` hint: `click 58 39` (the hint now at cols 58–59), `click 40 14`.
7. Quick Cast menu: `click 100 30` (close dropdown), `click 114 39` (`Esc leave`), `drag 18 3 22 3`, `click 19 3 right`, `click 25 16` Quick Cast… → `┏ Quick Cast · 4 bytes: hexe → 127.0.0.1:9000`.

### Transmuter
- **Panels:** `click 20 8` (Traffic row 7), `drag 91 7 115 7`, `click 94 7 right`, `click 85 11` (Send to Transmuter), `click 70 39` (toast `✓ Sent 24 B to Transmuter`) → `Input · 24 B`. `click 15 2` Decode as ▾, `click 18 10` Base64 decode → `Output 1 · Base64 decode · 17 B`. `click 20 24 right` → panel menu.
- **Recipe:** `click 24 0` → `Operations · 146`, `Recipe · 0 steps`, Input `No input yet`. Context line now has `open save share`. `click 5 5` selects Upper case, a second `click 5 5` adds it. `click 20 15 right` → step menu. `click 20 25 right` → recipe menu (opens one row above the click). Suggest recipe… `click 25 26` → `┏ Suggest recipe · after step 1`, [ Close ] `65 29`. Open… `25 29`, Save as… `25 31`, Details… `25 32`, Import… `25 34`, Export… `25 35`. `click 114 0` (`share`) → toast `✓ Share string copied`.
- **HMAC:** `scroll 20 6 down --count 40`, then up 6 ×4, down 15, up 9, down 4 → `HMAC  key`; `click 5 8` ×2 → step `? HMAC fill in`, `Key hex ▾`. The wheel step size varies (one 4-notch wheel moved ~5 rows, the next ~25).

### Comparer
1. `click 20 7 right`, `click 25 13` (Send to Comparer (response)).
2. `click 20 21 right` (menu opens at row 12), `click 25 25`.
3. `click 66 39` (toast `✓ Sent to Comparer #2`) → Comparer with both items. `click 12 13` (Words) → `◂ 1/8 ▸`.
4. `click 10 2 right` → `┏ #1 · Proxy #6 · response` item menu; `click 20 20 right` → diff menu.
5. `resize 70 24` → lists stacked above the diffs.

### 80x24 pass
Replayed: Apprentice lens + views + sheet (`click 30 23`); SEND-R (toast `click 40 23`), [ Cast ], Cast Settings (`click 60 1`), Group… (`click 43 1`), [ Add ] (`click 27 13`), tab menu; insertion via SPC (`click 73 23`) › `scan points` (`click 26 12`), dropdown, New Cast…, [ Run ] (`click 31 18`); Ritual tabs; Transmuter recipe + right-click › Add step… (`click 25 5`); Comparer; Recast stacked at 72x30. Everything reached at 120x40 in that list was reachable at 80x24. Changes: F-MC-04, F-MC-10, F-MC-19, F-MC-20.

## 3. Friction log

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

## 4. Regressions (compared with `ux-loop/iter-02/parts/nav-report-mouse.C.md`)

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
