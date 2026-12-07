# Navigation report: mouse-only, group C (Apprentice, Recast, Ritual, Insertion points and Quick Cast, Transmuter, Comparer)

Session `msC`. Size is 120x40 unless noted. `start` means the example project (`--example`). No key events were sent.

Abbreviations used in the paths:
- **LC** = `click 2 0`, the lens chip at the left of the context line. It opens the Go-to menu.
- **GT X** = click the "Go to X" row in that menu: Apprentice `10 9`, Recast `10 11`, Ritual `10 12`, Transmuter `10 13`, Comparer `10 14`, Traffic `10 3`.
- **PAL** = click `^P palette` in the status-line hints.
- **SEND-R** = `click 20 7 right` on Traffic row #6, then `click 25 7` (Send to Recast).

Way back to the start view: **LC, then GT Traffic (2 clicks)**, from every lens and tool unless stated otherwise.

Counts (95 ids): **yes 60 · partial 7 · no 16 · n/a 12**.

## 1. Summary table

| id | reached | actions | discovery | way back | 80x24 ok |
|---|---|---|---|---|---|
| apprentice-window | yes | 4 (LC, GT Apprentice, PAL, row 1) | help screen (palette) | yes, click outside window + 2 | yes (as sheet) |
| apprentice-sheet | yes (80x24) | 4 | help screen (palette) | yes, click above sheet + 2 | yes |
| apprentice-window-off | yes | 4 | palette | yes, 3 | yes |
| apprentice-window-connected | partial (no client: "waiting for an MCP client") | 9 (`--no-example`) | visible ([ Start ]) | yes, 3 | not tried |
| apprentice-window-halted | yes | ~14 (`--no-example`) | palette | yes, 3 | not tried |
| apprentice-window-tier2 | partial (no pending card) | ~10 (`--no-example`) | palette (wheel scroll) | yes, 3 | not tried |
| apprentice-card-recipe | n/a | – | needs an MCP client handing work back | – | – |
| apprentice-card-note | n/a | – | needs an MCP client | – | – |
| apprentice-card-send | n/a | – | needs an MCP client at Tier 2 | – | – |
| apprentice-card-refusal | n/a | – | needs an MCP client | – | – |
| apprentice-about-menu | no | 3 strategies, see F-MC-06 | – | – | – |
| apprentice-thread-switcher | n/a | – | needs the local model driver | – | – |
| apprentice-prompt-states | n/a | – | needs a local model | – | – |
| apprentice-remote-consent | n/a | – | needs a remote model | – | – |
| apprentice-tier2-confirm | no | palette "Start (Tier 2)" ran with no confirm (F-MC-05) | – | – | – |
| apprentice-import-recipe | n/a | – | needs a recipe card | – | – |
| tier3-run-panel | partial (opens; Tier 3 off, no model) | 8 (LC, GT, PAL, scroll ×2, click, click) | palette | yes, only via the status hint `Esc hide` | not tried |
| tier3-approvals | no | tab labels can't be clicked; needs a local model | – | – | – |
| apprentice-lens | yes | 2 | visible (Go-to menu) | yes, 2 | yes |
| apprentice-inbox | yes | 2 | default view | yes, 2 | yes |
| apprentice-thread | yes | 3 | visible view word | yes, 2 | not tried |
| apprentice-activity | yes | 3 | visible view word | yes, 2 | not tried |
| apprentice-cage | yes | 3 | visible view word | yes, 2 | not tried |
| apprentice-memory | yes | 3 | visible view word | yes, 2 | not tried |
| apprentice-memory-proposal | n/a | – | needs memory written by the agent | – | – |
| apprentice-memory-confirms | n/a | – | needs memory files | – | – |
| apprentice-delete-handoffs | n/a | – | needs finished handoffs | – | – |
| recast | yes | 2 | Go-to menu | yes, 2 | yes |
| recast-empty | yes | 2 | Go-to menu | yes, 2 | yes |
| recast-request | yes | 4 (SEND-R, LC, GT) | trial-and-error (right-click a row) | yes, 2 | yes |
| recast-response | yes | 5 (+ [ Cast ]) | visible button | yes, 2 | yes |
| recast-stacked | yes | 5 + resize to 72 cols | layout | yes, 2 | n/a (<80) |
| recast-in-flight | no | a cast takes 0–3 ms; the state can't be seen | – | – | – |
| recast-error | no | text-input-required (a blank tab asks you to type a target) | – | – | – |
| recast-attempts | yes | 6 (second Cast after a pause) | visible | yes, 2 | yes |
| recast-change-marks | yes | ~10 (edit via Transmute…) | trial | yes, 2 | yes |
| recast-length-warning | partial | 4 (only "auto length" in the rule; a mismatch needs typing) | visible | yes | yes |
| recast-withheld-vars | no | text-input-required (`{{var}}`) | – | – | – |
| recast-hook-note | no | hooks are not set up; not attempted | – | – | – |
| recast-rename | yes | 6 (4 + right-click the item in the context line, Rename tab) | trial-and-error | yes, Cancel + 2 | yes |
| recast-close-confirm | yes | ~12 | trial | yes, Cancel + 2 | not tried |
| recast-tab-menu | yes | 5 (right-click `12 0`) | trial-and-error | yes, click outside + 2 | yes |
| recast-template-picker | no | opens from a Map service, outside my group; not attempted | – | – | – |
| recast-follow-redirect | partial | 6: `[ Follow redirect ]` button, no modal | visible button | yes, 2 | not tried |
| cast-settings | yes | 5 | visible button | yes, 2 | yes |
| cast-settings-options | yes | 6 (opts tab) | visible | yes, 2 | not tried |
| cast-settings-selection | yes | 7 (drag in the request, `sel` tab) | visible | yes, 2 | not tried |
| cast-edit-decoded | yes | 8 | visible button | yes, Cancel | not tried |
| cast-transmute-selection | yes | 8 | visible button | yes, Cancel | not tried |
| recast-group-dialog | yes | 5 | visible button | yes, Cancel | yes |
| recast-group-bar | yes | 6 ([ Add ]) | visible | yes, 2 | yes ([ + New ] drops off the bar) |
| recast-cast-group-confirm | no | [ Cast group ] sent at once, no confirm | – | – | – |
| recast-group-delete | yes | 9 (chip ▾, Group…, Delete group) | visible | yes, Cancel ×2 | not tried |
| recast-not-sent | no | needs a failing group | – | – | – |
| recast-bench-menu | yes (≥150 cols) | 6 (SEND-R…, resize to 160, right-click a bench item) | trial | yes, click outside | n/a |
| recast-marked-menu | no | Mode › Mark rows does nothing visible | – | – | – |
| ritual | yes | 2 | Go-to menu | yes, 2 | yes |
| ritual-template | yes | 4 (right-click row 6, Send to Ritual, LC, GT) | trial | yes, 2 | yes |
| ritual-positions | yes | 5 ([Auto §]) | visible | yes, 2 | yes |
| ritual-payloads | yes | 6 | visible tab | yes, 2 | yes |
| ritual-oracle-payloads | yes | ~14 (clicks on `›`; every other one ignored) | trial | **no** for the field (stuck on Oracle); the lens yes, 2 | not tried |
| ritual-options | yes | 6 | visible tab | yes, 2 | not tried |
| ritual-out-of-scope | no | every example target is in scope; scope editing is outside my group | – | – | – |
| ritual-results | yes | ~12 (drag, [Add §], Payloads, `›` to Numbers, ▶ Start) | visible | yes, 2 | yes |
| ritual-results-menu | yes | 13 (right-click a row) | trial | yes, click outside | not tried |
| ritual-results-marked | yes | 14 (Mark as A) | menu | yes, 2 | not tried |
| ritual-quick-cast-results | yes | 9 (insertion, New Cast…, Run) | menu | yes, 2 | yes |
| insertion-mode | yes | 6 (4 + `F8 mode` hint + Insertion points) | visible hint | yes, 2 | yes, through Space menu › scan points (the hint is gone at 80 cols) |
| insertion-dropdown | yes | 7 (click a candidate) | trial | yes, click outside | yes |
| insertion-no-checks | no | 5 points tried; each had at least one check | – | – | – |
| quick-cast-menu | yes | 7 (drag, right-click, Quick Cast…) | menu | yes, click outside | not tried |
| quick-cast-new | yes | 8 | menu | yes, Cancel | yes |
| quick-cast-from-file | partial | 8: opens; the File field needs typing (text-input-required) | menu | yes, Cancel | not tried |
| quick-cast-proposed | n/a | – | needs an Apprentice proposal | – | – |
| quick-cast-overwrite | yes | ~17 (save as config twice) | trial | yes, Cancel | not tried |
| transmuter | yes | 2 | Go-to menu | yes, 2 | yes |
| transmuter-jwt | no | no JWT in the example traffic; needs typing (text-input-required) | – | – | – |
| transmuter-decode-picker | yes | 7 (select the cookie value in Traffic, right-click, Send to Transmuter, LC, GT, Decode as ▾) | visible | yes, 2 | not tried |
| transmuter-panel-menu | yes | 9 | trial (right-click) | yes, click outside | not tried |
| recipe-view | yes | 3 (`recipe` word in the context line) | visible | yes, 2 | yes |
| recipe-add-operation | yes | 3 at 120 (pane "Operations · 146"); 5 at 80x24 (right-click › Add step…) | visible / trial | yes | yes |
| recipe-step-menu | yes | 6 | trial (right-click a step) | yes | not tried |
| recipe-suggest | yes | 5 (right-click the empty recipe area › Suggest recipe…) | trial | yes, [ Close ] | not tried |
| recipe-open | yes | 4 (`open` in the context line) | visible | yes, Cancel | not tried |
| recipe-save-as | yes | 6 (`save`) | visible | yes, Cancel | not tried |
| recipe-details | yes | 5 | trial (right-click) | yes, Cancel | not tried |
| recipe-share | no | `share` and menu Share… copy without a modal | – | – | – |
| recipe-export | yes | 7 | trial | yes, Cancel | not tried |
| recipe-import | yes | 5 | trial | yes, Cancel | not tried |
| recipe-hmac-key | partial | ~20 (wheel-scroll the operations to HMAC, click ×2): an inline Key field, no modal, needs typing | trial | yes | not tried |
| recipe-failed | no | the recipe Input can't be filled by mouse (text-input-required) | – | – | – |
| comparer | yes | 2 | Go-to menu | yes, 2 | yes |
| comparer-list-menu | yes | 7 | trial (right-click) | yes, click outside | not tried |
| comparer-diff-menu | yes | 8 (Words, right-click the diff) | trial | yes, click outside | not tried |
| comparer-stacked | yes | resize to 70 cols | layout | yes | n/a |

## 2. Path per surface (exact, from a fresh launch)

### Apprentice
- **apprentice-lens / inbox:** `click 2 0`, `click 10 9`. Views: `click 20 0` thread, `click 29 0` activity, `click 39 0` cage, `click 45 0` memory.
- **apprentice-window / window-off:** the lens path, `wait` until a toast clears, `click 98 39` (^P palette), then `click 40 5` (the "Apprentice window" row; it was already selected, so one click ran it). What I tried first: the hint "M-Sh-A window" (`35 39`) and "Apprentice off" (`3 39`) did nothing. Next, the `Space menu` hint (`114 39`) opened a Space menu with no Apprentice-window row; its `palette` row opens the same palette.
- **apprentice-sheet (80x24):** `click 2 0`, `click 10 9`, `click 60 23`, `click 30 5`. Hide it by clicking above the sheet.
- **[ Start ] in the example project:** `click 56 26` only toasts "The Apprentice is unavailable in the example project".
- **`--no-example` route:**
  1. `start --no-example`, `click 30 5` (Temporary project), `click 62 23` ([ Keep lens ] on the lens-default note), LC, GT Apprentice, `wait 6`, PAL.
  2. Wheel-scroll down 20, up 30, down 20 until the selection lands on "Start the Apprentice (Tier 2, scope-caged send)".
  3. `click 40 10` selects it and the list re-scrolls; `click 40 20` runs it.
  4. The window shows `Tier 2 scope-caged send · local` and "waiting for an MCP client". No confirm modal appeared.
- **halted:** click outside, wait, PAL, `click 40 6` (the Halt row; this only selects it), `click 40 20` (runs it). Toast "Apprentice halted". Then wait, PAL, `click 40 5`: the window shows "Halted at 11:29:43".
- **connected:** in the halted window, `click 56 27` ([ Start ]) → `Tier 1 read-only · local`, "waiting for an MCP client". There is no "N connected" line without a client.
- **about-menu (not reached):**
  - Clicks on the window's `about` line (`click 54 20`, `click 65 20`, `click 54 20 right`) did nothing.
  - `click 103 39` (M-; menu) opened the Space menu instead.
  - Palette "What the question is about" (select, then run) only opened the window.
  - Gave up.
- **tier3-run-panel:** PAL, `scroll 50 12 down --count 20`, `scroll … up --count 3`, `click 40 14`, `click 40 20` → `┏ Apprentice · Tier 3 run`. `click 103 16` (Approvals tab) changed nothing; `click 20 20` (outside) changed nothing; `click 115 39` (status "Esc hide") closed it.

### Recast
- **recast-request:** `click 20 7 right`, `click 25 7`, `click 2 0`, `click 10 11`. Cast: `click 3 1`. A second `click 3 1` right after it was ignored; a later `click 4 1` worked (attempts `1 200  2 200`).
- **cast-settings:** `click 100 1`. Opts tab: `click 115 22`. The sel tab needs `click 99 22`; my first `click 96 22` missed the 3-letter label.
- **edit-decoded / transmute selection:**
  1. `drag 33 10 57 10` (the prefs cookie), then the sel tab.
  2. `click 82 28` opens [ Edit decoded ]; `click 101 28` opens [ Transmute… ].
  3. In Transmute, pick `url-encode-all` (`click 30 14`), then [ Apply ] (`click 26 26`).
  4. The rule shows `•`, the attempts strip shows `draft`, and the gutter shows `▎` (only after a later redraw).
- **tab menu / rename / close:** `click 12 0 right`, then Rename (`click 20 1`) or Close tab → `┏ Close tab?`. Close tab is on row 8 once a selection has added a Pivot section to the menu.
- **group:**
  1. `click 82 1` [ Group… ], then `click 49 21` [ Add ] → the bar shows `[ Cast group ]  group Group 1 · 1 of 1 ▾`.
  2. `click 15 1` casts at once, with no confirm.
  3. `click 40 1` (chip) opens a menu; `click 20 10` Group…; `click 56 23` [ Delete group ] → `Delete group?`.
- **follow redirect:** `click 20 5 right` (row 4, POST /login), `click 25 6`, LC, GT Recast, `click 3 1` → the bar shows `[ Follow redirect ]`. `click 18 1` followed the redirect at once.
- **new / error:** `click 113 1` [ + New ], then `click 3 1` opens the target field for typing ("Set the target first · Enter sets it").
- **stacked:** `resize 72 30`.
- **bench:** `resize 160 40`, then `click 6 13 right` → a menu with only "Add to group… Ctrl+F5".
- **marked (not reached):** the status hint `F8 mode` (`click 85 39`), then `click 40 15` Mark rows (twice). Nothing showed and the status didn't change.

### Ritual
1. `click 20 7 right`, `click 25 8` (Send to Ritual), LC, `click 10 12`.
2. Positions: `click 98 5` [Auto §] (6 positions), or `drag 18 4 22 4` + `click 77 5` [Add §].
3. `click 14 1` Payloads. Type `›` clicks (re-measured each time, since the `›` moves): Wordlist file → Numbers → … → Oracle payloads.
4. `click 24 1` Options. `click 112 1` ▶ Start → Results.
5. `click 10 7 right` opens the row menu; `click 20 20` Mark as A → `Results · 1 marked`, and the row shows `A`.

### Insertion points and Quick Cast
- **Main path:**
  1. SEND-R, LC, GT Recast, `click 57 39` (F8 mode), `click 40 14` (Insertion points) → status `INSERTION 1/9 path.segment`.
  2. `click 19 3` → `┏ param.value · 11 checks match`.
  3. `click 25 13` New Cast… → `┏ New Cast → 127.0.0.1:9005`. Click Save `›` until it reads `config`.
  4. [ Run ] (`click 52 26`) → Ritual `1 Quick Cast: New Cast`, 256 results.
  5. Repeating with the same name gives `┏ Overwrite the saved Cast?`.
- **From file:** `click 25 13` (the row had moved after a saved Cast was added).
- **Quick Cast menu:** `drag 18 3 22 3`, `click 19 3 right`, `click 25 11`.
- **no-checks attempts:** `10 3` path.segment (4 checks), `19 3` param.value (11), `20 5` header.value:standard (8), `12 4` header:Host (1).

### Transmuter
- **Panels:**
  1. `click 2 0`, `click 10 3`, `click 20 8` (row 7).
  2. Drag the cookie value from `91 7` to `115 7`, `click 94 7 right`, `click 85 9` (Send to Transmuter).
  3. LC, `click 10 13`, `click 15 2` (Decode as ▾), `click 18 10` (Base64 decode) → Output 1.
  4. `click 20 22 right` opens the panel menu.
- **Recipe:**
  - `click 24 0` opens the recipe view.
  - In the operations list, `click 5 5` selects and a second `click 5 5` adds the step.
  - `click 20 15 right` opens the step menu.
  - `click 20 20 right` (empty recipe area) opens the recipe menu: Details…, Share…, Import…, Export…, Suggest recipe….
  - Context-line words: `open` (`click 106 0`), `save` (`click 111 0`), `share` (`click 116 0` → toast "Share string copied").
- **HMAC:** wheel-scroll the operations list to "HMAC key", click twice → an inline step with `Key hex ▾`.

### Comparer
1. In Traffic, `click 20 7 right`, then `click 25 11` (Send to Comparer (response)).
2. `click 20 21 right`, then `click 25 25`.
3. LC, `click 10 14`, `click 12 13` (Words).
4. `click 10 2 right` opens the item menu; `click 20 20 right` opens the diff menu.
5. `resize 70 24` shows the stacked layout.

### 80x24 pass
Replayed the Apprentice sheet, Recast, Cast Settings, the Group dialog, the tab menu, insertion (through Space menu › scan points), New Cast, Run, Ritual tabs, Transmuter panels and recipe, and Comparer. Every surface I reached at 120x40 was still reachable. Changes at this size are logged in F-MC-26, F-MC-27, F-MC-28 and F-MC-30.

## 3. Friction log

- **F-MC-01** `inconsistent-binding`
  - What happened: a second click on the same button within about 0.5 s is dropped (Recast `[ Cast ]`, Ritual Type `›`). Four clicks on the Ritual Type `›` showed `Wordlist file`, `Wordlist file`, `Wordlist file`, `Numbers`.
  - Expected: two casts, or two steps through the list.
- **F-MC-02** `mouse-target-too-small`
  - What happened: in the command palette, clicking a row that isn't selected only selects it. The list then re-scrolls so the selection sits on the bottom row, so a second click at the same spot hits a different action. After two clicks on "Wipe Apprentice memory" at row 12, `┃▸ Apprentice: Apprentice cage` sat at row 20.
- **F-MC-03** `hidden-affordance`
  - What happened: the inbox says `M-Sh-A opens the window.` and the status hint reads `M-Sh-A window`, but neither can be clicked. The window is only reachable through the palette (or Space › palette).
  - Expected: a mouse entry to the window.
- **F-MC-04** `dead-end`
  - What happened: in the example project the window offers `[ Start ]  starts it at Tier 1`. Clicking it only toasts `The Apprentice is unavailable in the example project`, and the window doesn't warn about this before the click.
- **F-MC-05** `dead-end`
  - What happened: palette "Start the Apprentice (Tier 2, scope-caged send)" started Tier 2 at once: `┏ Apprentice ━━ Tier 2 scope-caged send · local ━┓`.
  - Expected: the `Start the Apprentice at Tier 2?` confirm first. It never appeared.
- **F-MC-06** `no-mouse-path`
  - What happened: `about  no selection attached` in the window doesn't react to a left or right click, and the palette's "What the question is about" opened nothing.
  - Expected: the about menu.
- **F-MC-07** `modal-trap`
  - What happened: the Tier 3 run panel's tabs (`Run  Plan  Activity  Facts  Coverage  Approvals`) can't be clicked. A click outside doesn't close the panel, although it does close the Apprentice window. The only mouse exit is the status hint `Esc hide`.
- **F-MC-08** `focus-unclear`
  - What happened: the Apprentice lens view words `inbox  thread  activity  cage  memory` show no text marker for the current view (colour only, if any).
- **F-MC-09** `hidden-affordance`
  - What happened: for about 5 s after each toast, the toast replaces the status-line hints (`^P palette`, `Space menu`, `F8 mode`). Clicks where a hint was do nothing. Example: `39 | Apprentice off │ … ✗ Proxy not started: port in use`.
- **F-MC-10** `inconsistent-binding`
  - What happened: in the Apprentice window, the hint `M-; menu` opens the global Space menu. While that menu is open, the window text changes from `^P › Start` to `p › Start`.
- **F-MC-11** `hidden-affordance`
  - What happened: the Recast tab menu (rename, duplicate, close) only opens with a right-click on the item name in the context line.
  - With text selected, the menu gains a `Pivot · prefs · cookie…` section on top. Every row shifts down 4, so a remembered row position hits a separator.
- **F-MC-12** `focus-unclear`
  - What happened: after Transmute selection › Apply, the gutter showed no change mark (`  6 Cookie: sid=…`). The `▎` appeared only after a later redraw (`  6▎Cookie:`).
- **F-MC-13** `dead-end`
  - What happened: `[ Cast group ]` cast at once (attempt `4 200` appeared).
  - Expected: a `┏ Cast group?` confirm. None appeared.
- **F-MC-14** `dead-end`
  - What happened: a 302 offers a `[ Follow redirect ]` button that follows at once.
  - Expected: the `┏ Follow redirect?` modal. None appeared.
- **F-MC-15** `text-input-required`
  - What happened: `[ + New ]` then `[ Cast ]` opens the target for typing (`to https://`, "Enter sets it"). Clicking away gives `! Target unchanged · Not a host and port:`.
  - So the error state can't be reached without typing.
- **F-MC-16** `no-mouse-path`
  - What happened: Mode › `Mark rows` (clicked twice) does nothing visible in Recast; the status stays `Recast › Request`.
  - Clicking a bench item moves focus to the Request editor, so Mark rows over the bench can't be reached by mouse.
- **F-MC-17** `inconsistent-binding`
  - What happened: in quick menus (Mode, palette), a row click sometimes runs the row and sometimes only selects it. It runs when the row was already selected. In context menus a single click always runs the row.
- **F-MC-18** `dead-end`
  - What happened: in Ritual Payloads, the Type selector's `‹` does nothing and `›` doesn't wrap around. Once on `‹ Oracle payloads ›`, the mouse can't pick another type, and the wheel does nothing either.
  - The `›` target also moves as the label width changes.
- **F-MC-19** `focus-unclear`
  - What happened: the Ritual header says `Template · 6 §`, but the template text shows no `§` marks. The positions appear only in the Positions list.
- **F-MC-20** `focus-unclear`
  - What happened: in insertion mode the candidates aren't marked in the text. Only the legend line `path.segment  path[0]=search   1/9` names the hot point.
- **F-MC-21** `inconsistent-binding`
  - What happened: clicking outside the insertion dropdown sometimes closes only the dropdown (status still `INSERTION`) and sometimes leaves insertion mode too.
- **F-MC-22** `hidden-affordance`
  - What happened: the recipe actions (Details, Import, Export, Suggest) only appear on a right-click in the empty Recipe area.
  - They aren't in the Space menu, and the palette lists 146+ operations first.
  - The empty state says `Ctrl+P › Add step…`, which gives no mouse route.
- **F-MC-23** `dead-end`
  - What happened: `share` (context line) and the recipe menu's `Share…` both just toast `✓ Share string copied`. No `┏ Share` modal appears, so the string can't be seen.
- **F-MC-24** `text-input-required`
  - What happened: after Send to Transmuter, the recipe view's Input still says `No input yet`; only the panels Input was filled.
  - So the recipe failure state and the JWT view can't be reached by mouse.
- **F-MC-25** `inconsistent-binding`
  - What happened: the Comparer item menu for a response item is titled `┏ Pivot · request #6`.
  - Expected: the item's own title (`#1 · <label>`).
- **F-MC-26** `layout-break`
  - What happened: after Words, the Comparer toolbar repeats "Modified": `Compare: Words  Bytes    ◂  1/8  ▸  Modified    Text  Hex    Modified  Removed  Added`.
  - At 80x24 the line is cut to `… Modified    Text  Hex`, so the legend is lost.
- **F-MC-27** `hidden-affordance`
  - What happened: at 80 cols the status line drops `F8 mode` (`Recast › Group 1 · 1 of 1 │ Intercept off  ^Space cast · ^P palette · M-; menu`). Insertion mode can then only be reached through Space menu › `scan points`.
- **F-MC-28** `layout-break`
  - What happened: at 80x24 the recipe view loses the Operations pane. Adding a step needs a right-click › `Add step…`, which opens the overlay `┏ Add operation · 146`.
- **F-MC-29** `mouse-target-too-small`
  - What happened: the Cast Settings tabs `sel  req  resp  opts` are 3–4-cell words packed into the rule. My first click (col 96) landed between labels.
- **F-MC-30** `layout-break`
  - What happened: at 72 cols, stacked Recast leaves the Response 3 rows (rows 16–19) under a 13-row Request and the Cast Settings pane.
  - `[ Cast Settings ]` and `[ + New ]` drop off the bar.
