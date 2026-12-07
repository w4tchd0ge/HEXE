# Navigation report · keyboard-only · group C · iter-02

Session `kbC2`, keyboard only (no mouse events). Sections: Apprentice, Recast, Ritual, Insertion points and Quick Cast, Transmuter, Comparer.
Start view = Traffic list right after `harness start` (120x40). New in this build: row 20 is preselected at start, so "send this row" paths are shorter.
"Way back" = Traffic list via `ctrl+g t` (2 actions) unless noted; it worked from every surface once overlays were closed with `esc`.
Raw log: `ux-loop/harness/run/kbC2.log`.
Environment note: other testers run in parallel; proxy port 8080 and Apprentice port 8072 were held by other sessions (`msC2`), which made Tier 2 fail to bind (`Cannot bind 127.0.0.1:8072`). That's the shared machine, not the app.

## 1. Summary table

Action count = keys from a fresh launch (one keyspec = one action).

| id | reached | actions | discovery | way back | 80x24 ok |
|---|---|---|---|---|---|
| apprentice-window | yes | 1 (`alt+shift+a`) | visible hint (lens empty state `M-Sh-A opens the window`, `^P` palette) | yes, `esc` + `ctrl+g t` (3) | n/a (<100 is the sheet) |
| apprentice-sheet | yes | 1 (at 80x24) | same | yes (3) | yes |
| apprentice-window-off | yes | 1 | same | yes (3) | yes |
| apprentice-window-connected | partial | 9 (new project, `alt+shift+a enter`) | visible hint (`[ Start ]`) | yes (3) | not rechecked |
| apprentice-window-halted | yes | +1 (`shift+f9`) | help screen (iter-01 knowledge; not in window hints) | yes (3) | not rechecked |
| apprentice-window-tier2 | partial | +3 (palette `tier 2`) | visible hint ("started from the palette only") | yes | not rechecked |
| apprentice-card-recipe | n/a | – | needs an MCP client handing work back | – | – |
| apprentice-card-note | n/a | – | needs an MCP client | – | – |
| apprentice-card-send | n/a | – | needs an MCP client at Tier 2 | – | – |
| apprentice-card-refusal | n/a | – | needs an MCP client | – | – |
| apprentice-about-menu | no | ~12 | palette `What the question is about` runs, nothing opens; help filter `about` → no keys; Space menu has no row | – | – |
| apprentice-thread-switcher | n/a | – | needs local model driver | – | – |
| apprentice-prompt-states | n/a | – | needs local model | – | – |
| apprentice-remote-consent | n/a | – | needs remote model | – | – |
| apprentice-tier2-confirm | no | – | palette Start Tier 2 went straight to starting (bind failed), no confirm shown | – | – |
| apprentice-import-recipe | n/a | – | needs recipe card | – | – |
| tier3-run-panel | partial | 3 (palette `tier 3` enter) | visible hint (window/lens text "palette › Tier 3 run panel") | yes, `esc` (1) | not rechecked |
| tier3-approvals | partial | +4 (`right`×4) | visible hint (status `Right view`) | yes | not rechecked |
| apprentice-lens | yes | 2 (`ctrl+g a`) | visible hint (Go to menu letter `A`, bold+underline) | yes (2) | yes |
| apprentice-inbox | yes | 2 | visible hint | yes (2) | yes |
| apprentice-thread | yes | 3 (`alt+right`) | visible hint (`M-Right view`) | yes (2) | yes |
| apprentice-activity | yes | 4 | visible hint | yes (2) | not rechecked |
| apprentice-cage | yes | 5 | visible hint | yes (2) | not rechecked |
| apprentice-memory | yes | 6 | visible hint | yes (2) | not rechecked |
| apprentice-memory-proposal | n/a | – | needs memory files from an agent | – | – |
| apprentice-memory-confirms | n/a | – | needs memory files | – | – |
| apprentice-delete-handoffs | n/a | – | needs finished handoffs | – | – |
| recast | yes | 2 (`ctrl+g r`) | visible hint (Go to letter `R`) | yes (2) | yes |
| recast-empty | yes | 2 | visible hint | yes (2) | not rechecked |
| recast-request | yes | 2 (`ctrl+r alt+shift+r`) | visible hint (toast `Alt+Shift+R shows it`) | yes (2) | yes |
| recast-response | yes | 3 (+`ctrl+space`) | visible hint (status `^Space cast`) | yes (2) | yes |
| recast-stacked | yes | resize to 79 cols | n/a (width) | yes | yes at 79 |
| recast-in-flight | no | – | casts finish in 0–8 ms; state never visible | – | – |
| recast-error | yes | 9 (`ctrl+l end bksp×4 text enter ctrl+space`) | trial-and-error | yes (2) | not rechecked |
| recast-attempts | yes | 4 (second cast) | visible | yes (2) | yes |
| recast-change-marks | yes | 4 (`ctrl+end text:hello`) | visible | yes (2) | not rechecked |
| recast-length-warning | partial | ~6 | header `auto length`; menu row `Fix Content-Length · length matches`; no mismatch notice seen | yes | `auto length` dropped at 80 cols |
| recast-withheld-vars | yes | 6 (`text:{{foo}}`, cast) | visible (header `! vars not defined`, status `{{foo}} not filled`) | yes (2) | not rechecked |
| recast-hook-note | n/a | – | needs a hooks file written outside the app | – | – |
| recast-rename | yes | 3 (`f2`) | palette | yes, `esc` (1) | not rechecked |
| recast-close-confirm | yes | ~5 (edit + `ctrl+w`) | palette | yes, `esc` | not rechecked |
| recast-tab-menu | no | – | `shift+f10` = editor menu; `alt+v` view menu lists items only (no rename/close rows); palette has single actions only | – | – |
| recast-template-picker | no | – | needs a tab opened from a Map service; not retried | – | – |
| recast-follow-redirect | partial | 10 (`g j j j ctrl+r alt+shift+r ctrl+space`, palette `follow redirect`) | visible (`[ Follow redirect ]` button) + palette | yes | not rechecked |
| cast-settings | yes | 3 (`shift+f7`) | visible button `[ Cast Settings ]`, key from palette | yes, `shift+f7` | yes |
| cast-settings-options | yes | 6 (`tab tab 4`) | palette (`4 in Cast Settings`) | yes | not rechecked |
| cast-settings-selection | yes | 9 (select, `shift+tab 1`) | palette | yes | not rechecked |
| cast-edit-decoded | partial | +1 (`e`) | status hint `e edit decoded` (refused: nothing to decode) | yes | – |
| cast-transmute-selection | yes | +1 (`t`) | status hint `t transmute` | yes, `esc` | – |
| recast-group-dialog | yes | 3 (`ctrl+f5`) | visible button `[ Group… ]`, key from palette | yes, `esc` | yes |
| recast-group-bar | yes | +1 (`enter`) | visible (`[ Add ]`) | yes | not rechecked |
| recast-cast-group-confirm | no | – | `shift+f5` cast a 1-member in-scope group with no confirm | – | – |
| recast-group-delete | yes | 12 (`ctrl+f5` + `tab`×6 + `enter`) | trial-and-error (now a visible bold+underline focus) | yes, `esc` | – |
| recast-not-sent | no | – | not retried | – | – |
| recast-bench-menu | no | – | 160 cols: palette `Focus the rail`, `down` to bench item switches to Recast and `shift+f10` gives the editor menu | – | – |
| recast-marked-menu | yes | ~16 at 160x40 (`f8 m a enter`) | visible hint (status `Space mark · Enter act · a all`) | yes | n/a (needs rail) |
| ritual | yes | 3 (`alt+i ctrl+g i`) | visible hint (Go to letter `i`) | yes (2) | yes |
| ritual-template | yes | +1 (`alt+u`) | visible hint (`or Alt+U marks every parameter`) | yes | yes |
| ritual-positions | yes | 3 | visible | yes | yes |
| ritual-payloads | yes | 5 (`alt+right`) | visible hint (`M-Right view`) | yes | yes |
| ritual-oracle-payloads | yes | 12 (`down`, `right`×6) | trial-and-error | yes | not rechecked |
| ritual-options | yes | +1 | visible hint | yes | not rechecked |
| ritual-out-of-scope | yes | ~20 (`ctrl+l ctrl+a text enter f4 tab enter`) | visible | yes, `esc` | not rechecked |
| ritual-results | yes | 11 (`alt+i ctrl+g i alt+u alt+right down down enter text:aaa enter f4`) | visible hint (`▶ Start F4`) | yes (2) | yes |
| ritual-results-menu | yes | +1 (`shift+f10`) | help screen | yes, `esc` | not rechecked |
| ritual-results-marked | yes | +3 (`m j m`) | menu row `Mark as A … m` | yes | not rechecked |
| ritual-quick-cast-results | yes | 20 (insertion → New Cast → `enter`×9) | visible | yes (2) | not rechecked |
| insertion-mode | yes | 3 (`ctrl+r alt+shift+r f9`) | visible hint (Traffic status `F9 points`) | yes, `esc` | yes |
| insertion-dropdown | yes | 4 (`enter`) | visible hint (status `Enter checks`) | yes, `esc` | yes |
| insertion-no-checks | no | 20 | all 9 points have checks (4/11/1/8) in the example | – | – |
| quick-cast-menu | yes | ~25 (select text, `shift+f10`, down to `Quick Cast…`) | context menu | yes, `esc` | not rechecked |
| quick-cast-new | yes | 11 (dropdown `down`×6 `enter`) | visible row | yes, `esc` | yes |
| quick-cast-from-file | yes | 10 | visible row | yes, `esc` | not rechecked |
| quick-cast-proposed | n/a | – | needs Apprentice proposal | – | – |
| quick-cast-overwrite | yes | ~43 (save once, repeat with same name) | trial-and-error | yes, `esc` | – |
| transmuter | yes | 2 (`ctrl+g u`) | visible hint (Go to letter `u`) | yes (2) | yes |
| transmuter-jwt | yes | 5 (type JWT, `alt+t alt+t`) | palette | yes | not rechecked |
| transmuter-decode-picker | yes | +1 (`alt+d`) | palette | yes, `esc` | not rechecked |
| transmuter-panel-menu | yes | +1 (`shift+f10`) | help screen | yes, `esc` | not rechecked |
| recipe-view | yes | 5 (`ctrl+g u alt+v down enter`) | visible hint (context line `panels  recipe`; `alt+v` from palette) | yes (2) | yes |
| recipe-add-operation | yes | 6–7 (`enter` focuses Operations, `enter` adds) | visible hint (`Enter add step`) | yes | yes (modal `┏ Add operation · 146` at 80 cols) |
| recipe-step-menu | yes | ~9 (`shift+f10` on a step) | help screen | yes, `esc` | not rechecked |
| recipe-suggest | yes | +3 (palette `Suggest recipe (Magic)…`) | palette | yes, `esc` | not rechecked |
| recipe-open | yes | +3 (palette) | palette (empty-state text) | yes, `esc` | not rechecked |
| recipe-save-as | yes | +3 (palette) | palette | yes, `esc` | not rechecked |
| recipe-details | yes | +3 (palette `recipe name`) | palette (`recipe details` finds nothing) | yes, `esc` | not rechecked |
| recipe-share | no | – | palette `Copy recipe share string` and Space menu `share string…` only toast `✓ Share string copied`; `share` in the context line has no key | – | – |
| recipe-export | yes | +3 (palette) | palette | yes, `esc` | not rechecked |
| recipe-import | yes | +3 (palette) | palette | yes, `esc` | not rechecked |
| recipe-hmac-key | partial | +3 (palette `Add step: HMAC`) | palette | yes | inline `Key hex ▾ fill in` fields on the step, no `HMAC key` modal |
| recipe-failed | yes | 10 (palette `Add step: Base64 decode`, `tab text:%%%`) | trial-and-error | yes | not rechecked |
| comparer | yes | 2 (`ctrl+g c`) | visible hint (Go to letter `C`) | yes (2) | yes |
| comparer-list-menu | partial | ~17 (2× Send to Comparer, `shift+f10`) | help screen | yes, `esc` | not rechecked (title is `request #20` pivot, not `#N · label`) |
| comparer-diff-menu | yes | +3 (`tab tab shift+f10`) | help screen | yes, `esc` | not rechecked |
| comparer-stacked | yes | resize to 62 cols | n/a (width) | yes | yes |

Counts (95 ids): yes 63, partial 10, no 10, n/a 12 (stacked/apprentice-sheet counted as yes).

## 2. Path per surface (from the harness log, grouped)

- **Apprentice window**: `key alt+shift+a`. `enter` on `[ Start ]` in the example project → `Apprentice unavailable … in the example project. See the log.` + `[ Retry ]`.
- **About menu**: `?` + `text:about` → `No keys match "about"`; palette `about` → `Apprentice: What the question is about` + `enter` → nothing; `alt+;` Space menu has no `about` row. Unreached.
- **Connected / halted / Tier 2**: `ctrl+p text:new project enter text:kbtest enter y` (switch dialog), `enter` (keep lens), `alt+shift+a enter` → `Listening on 127.0.0.1:8072 · Tier 1 read-only`. `shift+f9` → `Halted at 13:46:26.` `ctrl+p text:tier 2 enter` → `Cannot bind 127.0.0.1:8072` (another tester held the port); no confirm before the attempt.
- **Tier 3**: `ctrl+p text:tier 3 enter`; opens on `Plan` (not the first tab `Run`); `right`×4 → Approvals `nothing waiting`.
- **Lens**: `ctrl+g a`; `alt+right`×4 for thread/activity/cage/memory.
- **Recast**: `ctrl+g r` (empty). With item: `ctrl+r alt+shift+r`, `ctrl+space`. Edit `ctrl+end text:hello`, `text:{{foo}}`, cast. `f2` rename; `alt+shift+t text:x ctrl+w` close confirm. `shift+f7`, `tab tab 4`; `shift+tab shift+tab ctrl+home shift+right×3 shift+tab 1` sel; `e`, `t`. `ctrl+f5 enter`, `shift+f5`, `ctrl+f5 tab×6 enter`. Redirect: `g j j j ctrl+r alt+shift+r ctrl+space`, palette `follow redirect`. Error: `ctrl+l end backspace×4 text:1 enter ctrl+space` → `Request failed · connection refused by policy`.
- **Ritual**: `alt+i ctrl+g i alt+u alt+right down down enter text:aaa enter f4`; `shift+f10`; `m j m`; `down right×6` Oracle; `ctrl+l ctrl+a text:http://example.com enter f4 tab enter` → out-of-scope.
- **Insertion / Quick Cast**: `ctrl+r alt+shift+r f9 enter`; `down×6 enter` New Cast; `down×5 enter` from file; Save `‹ config ›` (`down×8 right enter`), repeat (now `down×7`, list grew) → overwrite. Quick Cast menu: `ctrl+home right×14 shift+right×5 shift+f10 down×6 enter`. No-checks: `tab enter esc` ×8.
- **Transmuter**: `ctrl+g u`, JWT text, `alt+t alt+t`; `alt+d`; `alt+d down×4 enter tab shift+f10`. Recipe: `alt+v down enter`, `enter enter`; palette Open/Save as/Edit recipe name/Export/Import/Suggest/Add step: HMAC/Base64 decode.
- **Comparer**: `shift+f10 down×5 enter`, `k k shift+f10 down×5 enter`, `ctrl+g c`, `alt+w`, `shift+f10`, `tab tab shift+f10`.
- **160x40**: `ctrl+r ctrl+r`, palette `Focus the rail`, `down`×7 → bench, `shift+f10` (editor menu); `esc f8 m a enter` → `Act on 2 marked · Group 2 items…`.
- **80x24**: replayed the Apprentice sheet + lens, Recast + Cast Settings + Group, Ritual results, insertion dropdown + New Cast, Transmuter recipe + Add operation, Comparer; `resize 79 24` (stacked Recast), `resize 62 24` (stacked Comparer).

## 3. Friction log

**F-KC-01** `dead-end` · Apprentice `about` still unreachable: palette row `What the question is about` runs and nothing opens; help filter `about` finds no key.
```
┃ about  no selection attached          ┃
> Apprentice is off · ^P › Start the Apprentice
```

**F-KC-02** `dead-end` · `[ Start ]` in the example project → `The Apprentice is unavailable in the example project. See the log.` + `[ Retry ]`. Retry repeats it; no next step named (I had to know to make a new project).

**F-KC-03** `focus-unclear` · With the Apprentice window open, help still says `Here: global > proxy > history > list`.

**F-KC-04** `hidden-affordance` · Window status hints are crowded out on first open: `Apprentice │ Intercept off   Recording the example session… · M-; menu` (no `z open`/`Enter start`); they show only after something else runs.

**F-KC-05** `inconsistent-binding` · Tier 3 panel opens on `Plan` (bold+underline), not `Run`, the first tab; `right` from Approvals wraps to Run.

**F-KC-06** `dead-end` · No `Start the Apprentice at Tier 2?` confirm. The palette row went straight to starting (here: `Cannot bind 127.0.0.1:8072`, port held by a parallel session).

**F-KC-07** `inconsistent-binding` · `alt+shift+r` goes to Recast but `alt+shift+i` goes to Held (`Held ▾ proxy 127.0.0.1:46863`), not Ritual. The Ritual toast `✓ Sent to Ritual #1` still names no key to show it.

**F-KC-08** `inconsistent-binding` · Proxy address differs between surfaces: Traffic `127.0.0.1:9000`, Held `127.0.0.1:46863`, Switch-project dialog `The proxy on 127.0.0.1:8080 restarts`.

**F-KC-09** `focus-unclear` · Cast Settings `e` (refused, `Nothing to decode · edit the bytes in the request`) silently moves focus to the Request editor with the selection kept. My next `t` (meant for "transmute") replaced the selected `GET` with `t`:
```
Recast ▾ 1 t /search •  to http://127.0.0.1:9000
  1▎t /search?q=shoes&sort=name&page=2 HTTP/1.1
```

**F-KC-10** `hidden-affordance` · Group dialog shows no hints of its own. The status line shows the editor's `Ln 1, Col 1 · 0/288 B   No body · CRLF`, and the dialog lists no key for `[ Delete group ]` (6 tabs).

**F-KC-11** `dead-end` · No `Cast group?` confirm for an in-scope 1-member group (`shift+f5` sent at once). No `Follow redirect?` modal either (palette follows at once). Recast tab menu (rename/duplicate/close others) not found: `alt+v` lists items only.

**F-KC-12** `inconsistent-binding` · After `Follow redirect`, the request became `GET /account` but the context line still says `1 POST /login`.

**F-KC-13** `focus-unclear` · Ritual confirm dialogs (`Replace 12 results?`, `Attack a host out of scope?`) show button focus by colour only (`[ Start attack ]` red, `[ Cancel ]` orange, neither bold/reverse). `enter` with no `tab` cancelled (`Attack not started · results kept`), and the text `Tab, Enter replaces them` was my only clue.

**F-KC-14** `inconsistent-binding` · Ritual: header said `Payloads · 6 requests` (6 positions × 1 item), but `f4` produced `12 results`, with every other row an empty payload.
```
 ▸▌ 1 aaa      404   678
 ▌  2          200   914
 ▌  3 aaa      200   782
```

**F-KC-15** `focus-unclear` · After `esc` on the out-of-scope dialog, the progress line says `0/0 · idle` but the old result rows still show (better than iter-01, where they were gone, but the two disagree).

**F-KC-16** `focus-unclear` · Ritual template marks positions only by a dark-red background (`area bg=#5f0000`); `Template · 6 §` but no `§` in the text: colour-only.

**F-KC-17** `inconsistent-binding` · New Cast form: `Enter next field · Shift+Tab back`. Quick Cast from file: `Enter runs · Tab next field`. Also, while either modal is open, the status line still says `Insertion mode · Tab next · Enter for checks · Esc leaves`.

**F-KC-18** `hidden-affordance` · Saving a Cast adds a row to `Saved Casts`, so the dropdown rows below it move (`New Cast…` goes from `down`×6 to `down`×7). A replayed path lands on the wrong row (I hit `Ask Apprentice…`, then a recipe submenu).

**F-KC-19** `no-keyboard-path` · Recipe share modal: the context line shows `open save share`, but palette `Copy recipe share string` and Space `share string…` only toast `✓ Share string copied`. The string itself is never visible in a terminal without OSC 52.

**F-KC-20** `hidden-affordance` · Space menu tool rows (`recipe details…`, `share string…`, `import recipe…`, `export recipe…`) have no letter and `up`/`down`/`right` stay in the Go column. Only ~18 `tab`s reach them; the palette `Menu: next column` has no key.

**F-KC-21** `layout-break` · Space menu (`alt+;`) over the Apprentice window: the window's right border shows through the band, and three unlabeled rows (`Traffic`, `mark response as A`, `compare with A`) hang under the App column with no heading.

**F-KC-22** `hidden-affordance` · Comparer with two items shows `No comparison yet` until `alt+w`. The prompt sits only in the Item 2 diff pane (`Alt+W words · Alt+B bytes`), below the fold at 120x40.

**F-KC-23** `focus-unclear` · Transmuter panel menu (`shift+f10` on Output 1, row 20) still draws at row 4, far from its panel.

**F-KC-24** `focus-unclear` · Rail (160 cols): moving the rail cursor switches lenses at once. Landing on a bench item hands focus to the Recast editor (`Recast › Request`), so there is no bench menu by keyboard.

**F-KC-25** `layout-break` · At 79 cols, stacked Recast drops the open Cast Settings pane. At 80 cols the Request header loses `auto length`, Ritual filter chips lose `error match`, and status hints are cut to `^G go to`.

**F-KC-26** `inconsistent-binding` · Classic names remain: Comparer items `Proxy #19 · request`; Ritual dialog `The requests stay in Proxy › HTTP history`.

**F-KC-27** `hidden-affordance` · Recast `[ Cast ]` with an undefined variable sends anyway; only after the cast does the header show `! vars not defined`. Status `{{foo}} not filled · not defined`.

## 4. Regressions (vs `ux-loop/iter-01/parts/nav-report-keyboard.C.md`)

Worse:
- Apprentice window status hints: iter-01 found `z open` visible; now the first-open status line shows only `Recording the example session… · M-; menu` (F-KC-04).
- New: Cast Settings `e` moves focus to the request editor, so the next letter overwrites the selection (F-KC-09).
- New: Ritual result count doubles (`6 requests` → `12 results`) (F-KC-14).
- New: the recast context line keeps the old method/path after Follow redirect (F-KC-12).
- Tier 3 panel now opens on `Plan` instead of `Run` (F-KC-05; not noted in iter-01).

Better:
- Go to menu: every lens/tool row now has a bold+underlined letter (`R i u C e x`, `T H M F S J A`), so `recast`/`ritual`/`transmuter`/`comparer` went from "guessed/palette" to "visible hint" (was F-KC-01).
- View switchers (Apprentice `inbox thread…`, Tier 3 tabs, Cast Settings `sel req resp opts`) mark the active view with bold/background or bold+underline, not colour only (was F-KC-06).
- Group dialog: Tab focus is bold+underline on buttons and `›`/`▸` on rows (was F-KC-11, invisible).
- Recast undefined `{{foo}}` now shows `! vars not defined` and a status line (was F-KC-09, silent).
- Cast Settings `sel` shows the request selection (was F-KC-10, showed the response's).
- Target field (`ctrl+l`) no longer wipes on one backspace; `end` + edit works (was F-KC-08).
- Ritual: `esc` on out-of-scope keeps the old result rows (was F-KC-07 data loss; see F-KC-15).
- Transmuter recipe view reachable by a visible view switcher `panels  recipe` + `alt+v` (was palette only, F-KC-15).
- Comparer diff spans are bold+underline, not colour only (was F-KC-16 for Comparer).
- recast-request 8 → 2 actions, ritual 9 → 3, insertion-mode 9 → 3 (row 20 preselected at start).
- Ritual template still colour-only (no change); Transmuter panel menu position, classic names, 79-col Cast Settings drop, missing confirms (group cast, redirect, Tier 2), bench menu: unchanged.
