# Navigation report: mouse-only, group C (Apprentice, Recast, Ritual, Insertion points and Quick Cast, Transmuter, Comparer), iter-02

Session `msC2`. Size is 120x40 unless noted. `start` means the example project (`--example`). No key events were sent. Action counts are the clicks, drags, wheel events and waits after `start`, counted the same way as in iter-01.

Abbreviations used in the paths:
- **LC** = `click 2 0`, the lens chip (`Traffic ▾`, `Recast ▾`, …) at the left of the context line. It opens the Go-to menu.
- **GT X** = click the "Go to X" row in that menu: Traffic `10 3`, Map `10 5`, Apprentice `10 9`, Recast `10 11`, Ritual `10 12`, Transmuter `10 13`, Comparer `10 14`. The rows are the same at 80x24.
- **PAL** = click `^P palette` in the status-line hints (`99 39` in a lens view).
- **SEND-R** = `click 20 7 right` on Traffic row #6, then `click 25 9` (Send to Recast). **SEND-I** = the same right-click, then `click 25 10` (Send to Ritual).
- **NOEX** = `start --no-example`, `click 30 5` (Temporary project), `click 62 23` ([ Keep lens ]).

Way back to the start view: **LC, then GT Traffic (2 clicks)**, from every lens and tool unless the row says otherwise.

Counts (95 ids): **yes 62 · partial 8 · no 15 · n/a 10**.

## 1. Summary table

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

## 2. Path per surface (exact, from a fresh launch)

### Apprentice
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

### Recast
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

### Ritual
1. SEND-I, LC, GT Ritual → `Ritual ▾ 1 GET /search?q=hexe&sort…`, `no positions`.
2. `click 98 5` [Auto §] → `Template · 6 §`, six positions.
3. `click 14 1` Payloads. Type field: single clicks on `‹`/`›`/the label only select the row (`▸Type`). `dclick 30 5` → `Wordlist file`, `dclick 32 5` → `Numbers` → `Case modification` → `Character blocks` → `Null payloads` → `Oracle payloads` (✗ Oracle is off). `dclick 16 5` (`‹`) on Oracle → `Simple list`; on Wordlist file → `Numbers` (forward).
4. `click 24 1` Options; `click 112 1` ▶ Start → `Results 60`, `29 outliers`.
5. `click 10 7 right` → row menu; `click 20 20` Mark as A → `Results · 1 marked`, row `A`.

### Insertion points and Quick Cast
1. SEND-R, LC, GT Recast, `wait 5` (the toast hides `F8 mode`), `click 57 39` (`F8 mode`), `click 40 14` Insertion points → status `INSERTION  1/9 path.segment`, candidates underlined, legend on row 38.
2. `click 19 3` → `┏ param.value · 11 checks match`.
3. `click 25 13` New Cast… → `┏ New Cast → 127.0.0.1:9004`; `click 49 21` Save → `config`; `click 52 26` [ Run ] → `Ritual ▾ 1 Quick Cast: New Cast`, 256 results, Δ column.
4. Again: LC, GT Recast, F8 mode, Insertion points, `click 19 3`, `click 25 14` (New Cast… moved one row down after the saved Cast was added), Save `config`, [ Run ] → `┏ Overwrite the saved Cast?`.
5. From file: dropdown `click 25 13` → `┏ Quick Cast from file → 127.0.0.1:9004` (File needs typing).
6. Quick Cast menu: `click 112 39` (`Esc leave`), `drag 18 3 22 3`, `click 19 3 right`, `click 25 16` Quick Cast… → `┏ Quick Cast · 4 bytes: hexe → 127.0.0.1:9004`.
7. No-checks attempts: `20 7` header.value:standard (8), `20 10` / `40 10` cookie.value (8), `20 5` (8), `10 3` path.segment (4), `12 4` header:Host (1). A click outside (`30 32`) closed the dropdown and kept the mode every time.

### Transmuter
- **Panels:** `click 20 8` (Traffic row 7), `drag 91 7 115 7`, `click 94 7 right`, `click 85 11` (Send to Transmuter), LC, GT Transmuter → `Input · 24 B`. `click 15 2` Decode as ▾, `click 18 10` Base64 decode → `Output 1 · Base64 decode · 17 B`. `click 20 24 right` → panel menu.
- **Recipe:** `click 24 0` → `Operations · 146`, `Recipe · 0 steps`, Input `No input yet` (the panels input is not carried over). Single clicks on `Upper case` did nothing; `dclick 5 5` added the step. `click 20 15 right` → step menu. `click 20 25 right` → recipe menu (Add step…, Suggest recipe…, New, Open…, Save, Save as…, Details…, Share…, Import…, Export…). Share… → toast `✓ Share string copied`.
- **HMAC:** wheel the operations list down past the end, back up 25 → `HMAC  key`; `dclick 5 5` → step `? HMAC fill in`, `Key hex ▾`, `1 to fill in`.

### Comparer
1. `click 20 7 right`, `click 25 13` (Send to Comparer (response)).
2. `click 20 21 right` (menu opens at row 12 this time), `click 25 25`.
3. LC, GT Comparer, `click 12 13` (Words) → `◂ 1/8 ▸`.
4. `click 10 2 right` → `┏ request #6` item menu; `click 20 20 right` → diff menu.
5. `resize 70 24` → lists stacked above the diffs.

### 80x24 pass
Replayed: Apprentice lens + sheet + views; SEND-R, Recast, [ Cast ], Cast Settings, Group…, [ Add ], tab menu; insertion via Space menu › `scan points` (`click 76 23`, `click 26 12`), dropdown, New Cast…, [ Run ]; Ritual tabs; Transmuter recipe + Add step…; Comparer. Everything reached at 120x40 in that list was reachable. Changes are F-MC-05, F-MC-11, F-MC-15 and F-MC-16.

## 3. Friction log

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

## 4. Regressions (compared with `ux-loop/iter-01/parts/nav-report-mouse.C.md`)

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
