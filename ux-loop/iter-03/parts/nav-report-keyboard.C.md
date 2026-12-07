# Navigation report · keyboard-only · group C · iter-03

Session `kbC3`, keyboard only (no mouse events). Sections: Apprentice, Recast, Ritual, Insertion points and Quick Cast, Transmuter, Comparer.
Start view = Traffic list right after `harness start` (120x40), row 20 preselected. The context line is now row 0 (`Traffic ▾ proxy ▾ / …`).
"Way back" = Traffic list via `ctrl+g t` (2 actions) unless noted. It worked from every surface once overlays were closed with `esc`.
Raw log: `ux-loop/harness/run/kbC3.log`.
Environment: the proxy port was held by a parallel session in the new-project run (`✗ Proxy not started: port in use`). That is the shared machine, not the app. The Apprentice port 8072 was free, so Tier 1 and Tier 2 started this time.

## 1. Summary table

Action count = keys from a fresh launch (one keyspec = one action).

| id | reached | actions | discovery | way back | 80x24 ok |
|---|---|---|---|---|---|
| apprentice-window | yes | 1 (`alt+shift+a`) | visible hint (lens empty state `M-Sh-A opens the window`; no hint in Traffic) | yes, `esc` + `ctrl+g t` (3) | n/a (sheet) |
| apprentice-sheet | yes | 1 (at 80x24) | same | yes (3) | yes (status hints cut) |
| apprentice-window-off | yes | 1 | same | yes (3) | yes |
| apprentice-window-connected | yes | 9 (`ctrl+p text:new project enter text:kbtest enter y enter alt+shift+a enter`) | visible hint (`[ Start ]`, `Enter start`) | yes (3) | not rechecked |
| apprentice-window-halted | yes | +1 (`shift+f9`) | help screen (`[ Halt ]` is on the rule, but its key is not shown) | yes (3) | not rechecked |
| apprentice-window-tier2 | partial | +3 (palette `tier 2` enter) | visible hint ("started from the palette only") | yes (3) | not rechecked |
| apprentice-card-recipe | n/a | – | needs an MCP client that hands work back | – | – |
| apprentice-card-note | n/a | – | needs an MCP client | – | – |
| apprentice-card-send | n/a | – | needs an MCP client at Tier 2 | – | – |
| apprentice-card-refusal | n/a | – | needs an MCP client | – | – |
| apprentice-about-menu | no | ~8 | palette `What the question is about` runs and nothing opens; `tab` does nothing in the window; no Space-menu row | – | – |
| apprentice-thread-switcher | n/a | – | needs local model driver | – | – |
| apprentice-prompt-states | n/a | – | needs local model | – | – |
| apprentice-remote-consent | n/a | – | needs remote model | – | – |
| apprentice-tier2-confirm | no | – | palette Start Tier 2 started straight away (`Listening … Tier 2 scope-caged send`), with no confirm | – | – |
| apprentice-import-recipe | n/a | – | needs a recipe card | – | – |
| tier3-run-panel | partial | 3 (palette `tier 3` enter) | visible hint (window text "palette › Tier 3 run panel") | yes, `esc` (1) + 2 | not rechecked |
| tier3-approvals | partial | +4 (`right`×4) | trial-and-error (no hint names the tab keys) | yes | not rechecked |
| apprentice-lens | yes | 2 (`ctrl+g a`) | visible hint (Go to letter `A`, bold+underline) | yes (2) | yes |
| apprentice-inbox | yes | 2 | visible hint | yes (2) | yes |
| apprentice-thread | yes | 3 (`alt+right`) | visible hint (view words on the context line) | yes (2) | yes |
| apprentice-activity | yes | 4 | visible hint | yes (2) | yes |
| apprentice-cage | yes | 5 | visible hint | yes (2) | yes |
| apprentice-memory | yes | 6 | visible hint | yes (2) | not rechecked |
| apprentice-memory-proposal | n/a | – | needs memory files written by an agent | – | – |
| apprentice-memory-confirms | n/a | – | needs memory files | – | – |
| apprentice-delete-handoffs | n/a | – | needs finished handoffs | – | – |
| recast | yes | 2 (`ctrl+g r`) | visible hint (Go to letter `R`) | yes (2) | yes |
| recast-empty | yes | 2 | visible hint | yes (2) | yes |
| recast-request | yes | 2 (`ctrl+r alt+shift+r`) | visible hint (toast `Alt+Shift+R shows it`) | yes (2) | yes |
| recast-response | yes | 3 (+`ctrl+space`) | visible hint (status `^Space cast`) | yes (2) | yes |
| recast-stacked | yes | resize to 79 cols | n/a (width) | yes | yes at 79 (Cast Settings drops) |
| recast-in-flight | no | – | casts finish in 0 ms; the state is never visible | – | – |
| recast-error | yes | 11 (`ctrl+r alt+shift+r ctrl+l end bksp×4 text:1 enter ctrl+space`) | trial-and-error (`ctrl+l` not hinted in Recast) | yes (2) | not rechecked |
| recast-attempts | yes | 4 (second cast) | visible | yes (2) | yes |
| recast-change-marks | yes | 4 (`ctrl+end text:{{foo}}`) | visible | yes (2) | not rechecked |
| recast-length-warning | partial | ~5 | header `auto length`; no mismatch notice seen | yes | `auto length` drops at 80 cols |
| recast-withheld-vars | yes | 5 (`text:{{foo}}` + cast) | visible (`! vars not defined`, status `{{foo}} not filled`) | yes (2) | not rechecked |
| recast-hook-note | n/a | – | needs a hooks file written outside the app | – | – |
| recast-rename | yes | 3 (`f2`) | palette (iter-02 knowledge) | yes, `esc` | not rechecked |
| recast-close-confirm | yes | 5 (`text:x ctrl+w`) | palette | yes, `esc` | not rechecked |
| recast-tab-menu | no | ~4 | `alt+v` lists items only; `shift+f10` there closes it; palette has single rows (`Duplicate Recast tab`, `Close other Recast tabs`), no menu | – | – |
| recast-template-picker | yes | ~17 (`ctrl+g m down×12 shift+f10 esc ctrl+r alt+shift+r alt+t`) | trial-and-error + palette (`Change request template · Alt+T in Recast`) | yes, `esc` + 2 | not rechecked |
| recast-follow-redirect | partial | 10 (`g j j j ctrl+r alt+shift+r ctrl+space` + palette `follow redirect`) | visible `[ Follow redirect ]` + palette | yes | not rechecked |
| cast-settings | yes | 3 (`shift+f7`) | visible button; key from palette | yes, `shift+f7` | yes |
| cast-settings-options | yes | 6 (`tab tab 4`) | palette | yes | not rechecked |
| cast-settings-selection | yes | ~12 | palette | yes | not rechecked |
| cast-edit-decoded | partial | +1 (`e`) | status hint `e edit decoded` (refused: nothing to decode) | yes | – |
| cast-transmute-selection | yes | +1 (`t`) | status hint `t transmute` | yes, `esc` | – |
| recast-group-dialog | yes | 3 (`ctrl+f5`) | visible button `[ Group… ]`; key from palette | yes, `esc` | yes |
| recast-group-bar | yes | +1 (`enter`) | visible `[ Add ]` | yes | not rechecked |
| recast-cast-group-confirm | yes | 14 (out-of-scope target, `ctrl+f5 enter shift+f5`) | visible `[ Cast group ]`; only shown when a member is out of scope | yes, `esc` | not rechecked |
| recast-group-delete | yes | 8 (`ctrl+f5 tab×6 enter`) | trial-and-error (bold+underline focus) | yes, `esc` | – |
| recast-not-sent | yes | ~22 (2 members, first out of scope, `shift+f5 y`) | visible | yes (2) | not rechecked |
| recast-bench-menu | no | ~10 at 160x40 | landing on a bench item hands focus to the Recast editor; `shift+f10` = editor menu | – | n/a (needs rail) |
| recast-marked-menu | yes | ~16 at 160x40 (`… f8 m a enter`) | visible hint (Mode menu, status `Space mark · Enter act · a all`) | yes | n/a (needs rail) |
| ritual | yes | 3 (`alt+i ctrl+g i`) | visible hint (Go to letter `i`) | yes (2) | yes |
| ritual-template | yes | +1 (`alt+u`) | visible hint (`or Alt+U marks every parameter`) | yes | yes |
| ritual-positions | yes | 3 | visible | yes | yes |
| ritual-payloads | yes | 5 (`alt+right`) | visible hint (view words `Positions Payloads Options Results`) | yes | yes |
| ritual-oracle-payloads | yes | ~12 (`up right×6`) | trial-and-error | yes | not rechecked |
| ritual-options | yes | 6 | visible hint | yes | not rechecked |
| ritual-out-of-scope | yes | ~20 (`ctrl+l ctrl+a text enter f4 tab enter`) | visible | yes, `esc` | not rechecked |
| ritual-results | yes | 11 (`alt+i ctrl+g i alt+u alt+right down down enter text:aaa enter f4`) | visible hint (`▶ Start F4`) | yes (2) | yes |
| ritual-results-menu | yes | +1 (`shift+f10`) | help screen | yes, `esc` | not rechecked |
| ritual-results-marked | yes | +3 (`m j m`) | menu row `Mark as A … m` | yes | not rechecked |
| ritual-quick-cast-results | yes | 20 (insertion → New Cast → `enter`×9) | visible | yes (2) | not rechecked |
| insertion-mode | yes | 3 (`ctrl+r alt+shift+r f9`) | visible hint (`F8 mode`, Mode menu lists `F9`) | yes, `esc` | yes |
| insertion-dropdown | yes | 4 (`enter`) | visible hint (status `Enter checks`) | yes, `esc` | yes |
| insertion-no-checks | no | 27 | all 9 points have checks (4/11/11/11/1/8/8/8/8) | – | – |
| quick-cast-menu | yes | ~30 (select `shoes`, `shift+f10`, `down`×6, `enter`) | context menu row (no letter) | yes, `esc` | not rechecked |
| quick-cast-new | yes | 11 (dropdown `down`×6 `enter`) | visible row | yes, `esc` | yes |
| quick-cast-from-file | yes | 10 (`down`×5) | visible row | yes, `esc` | not rechecked |
| quick-cast-proposed | n/a | – | needs an Apprentice proposal | – | – |
| quick-cast-overwrite | yes | ~41 (save once to `config`, repeat with `down`×7) | trial-and-error | yes, `esc` | – |
| transmuter | yes | 2 (`ctrl+g u`) | visible hint (Go to letter `u`) | yes (2) | yes |
| transmuter-jwt | yes | 5 (type JWT, `alt+t alt+t`) | visible hint (status `M-T view`, view word `JWT`) | yes | not rechecked |
| transmuter-decode-picker | yes | +1 (`alt+d`) | visible hint (status `M-D decode`) | yes, `esc` | not rechecked |
| transmuter-panel-menu | yes | +2 (`tab shift+f10`) | help screen | yes, `esc` | not rechecked |
| recipe-view | yes | 5 (`ctrl+g u alt+v down enter`) | visible hint (`panels  recipe`) + `alt+v` from palette | yes (2) | yes |
| recipe-add-operation | yes | 7 | visible hint (`Enter add step`) | yes | yes |
| recipe-step-menu | yes | ~10 (`esc esc shift+f10` on a step) | help screen | yes, `esc` | not rechecked |
| recipe-suggest | yes | +3 (palette) | palette | yes, `esc` | not rechecked |
| recipe-open | yes | +3 (palette) | palette / empty-state text | yes, `esc` | not rechecked |
| recipe-save-as | yes | +3 (palette) | palette | yes, `esc` | not rechecked |
| recipe-details | yes | +3 (palette `edit recipe name`) | palette | yes, `esc` | not rechecked |
| recipe-share | no | +3 | palette `Copy recipe share string` only toasts `✓ Share string copied`; `share` on the context line has no key | – | – |
| recipe-export | yes | +3 (palette) | palette | yes, `esc` | not rechecked |
| recipe-import | yes | +3 (palette) | palette | yes, `esc` | not rechecked |
| recipe-hmac-key | partial | +3 (palette `Add step: HMAC`) | palette | yes | inline `Key hex ▾ fill in`, no `HMAC key` modal |
| recipe-failed | yes | ~10 (palette `New recipe`, `Add step: Base64 decode`, `tab text:%%%`) | trial-and-error | yes | not rechecked |
| comparer | yes | 2 (`ctrl+g c`) | visible hint (Go to letter `C`) | yes (2) | yes |
| comparer-list-menu | yes | ~17 (Send to Comparer ×2, `shift+f10`) | help screen | yes, `esc` | not rechecked |
| comparer-diff-menu | yes | +4 (`alt+w tab tab shift+f10`) | visible hint (status `M-W words`) + help | yes, `esc` | not rechecked |
| comparer-stacked | yes | resize to 62 cols | n/a (width) | yes | yes |

**Counts (95 ids): yes 68, partial 7, no 7, n/a 13.**

## 2. Path per surface (from `harness log`, grouped)

- **Apprentice window, off**: `key alt+shift+a`. First open now shows `Enter start · z open · Esc hide` in the status line.
- **About menu**: `key tab` (no change), `key ctrl+p text:about` → `Apprentice: What the question is about` → `enter` → nothing opens. `alt+;` Space menu: no `about` row. `?` help: `Here: global > proxy > history > list`. Not reached.
- **Connected / halted / Tier 2 / Tier 3**: `ctrl+p 'text:new project' enter`, `text:kbtest enter`, `y` (Switch project?), `enter` (lens note), `alt+shift+a enter` → `Listening on 127.0.0.1:8072 · Tier 1 read-only`, rule `[ Halt ]`. `shift+f9` → `Halted at 17:36:35.` `ctrl+p 'text:tier 2' enter` → `Tier 2 scope-caged send` with no confirm. `shift+f9 ctrl+p 'text:tier 3' enter` → panel on `Plan`; `right`×4 → Approvals `nothing waiting`.
- **Lens**: `ctrl+g a`, then `alt+right`×4 (thread, activity, cage, memory).
- **Recast**: `ctrl+g r` (empty). `ctrl+r alt+shift+r ctrl+space ctrl+space` (attempts). `ctrl+end 'text:{{foo}}' ctrl+space` (marks, vars). `ctrl+l end backspace×4 text:1 enter ctrl+space` (error). `f2` rename. `alt+shift+t text:x ctrl+w` (close confirm). `alt+v` (item list only), `shift+f10` closes it. Palette `duplicate` and `close other`: single rows only.
- **Cast Settings**: `shift+f7`, `tab tab 4` (opts), `shift+tab shift+tab ctrl+home shift+right×5 shift+tab 1` (sel), `e` (refused, focus stays), `t` (Transmute selection).
- **Groups**: `ctrl+f5 enter` (bar), `shift+f5` → `Cast group?` (`1 of 1 items is out of scope`), `y`. Second member: `ctrl+g t ctrl+r alt+shift+r ctrl+f5 enter shift+f5 y` → `Not sent · not sent · xGET /search failed`. `ctrl+f5 tab×7 backtab enter` → `Delete group?`.
- **Follow redirect**: `g j j j ctrl+r alt+shift+r ctrl+space` → `[ Follow redirect ]`; palette `follow redirect` → follows at once (context line now `GET /account`).
- **Template picker**: Recast `alt+t` → `Only for tabs opened from a URL · Target sends them`. `ctrl+g m down shift+f10` (service menu: no Recast row), `down×15 shift+f10` (/search), `esc up×3 shift+f10` (/backup: `Request it in Recast Ctrl+R`), `esc ctrl+r alt+shift+r` → `Template: #20 GET … M-T change`, `alt+t` → untitled list of templates.
- **Ritual**: `alt+i ctrl+g i alt+u alt+right down down enter text:aaa enter f4` → 6 results. `shift+f10`; `esc m j m` → `2 marked`. `alt+left alt+left up right×6` → Oracle payloads. `ctrl+l ctrl+a text:http://example.com enter f4` (from Payloads; field not visible there) → `Replace 6 results?`; `esc alt+left` shows `Target http://example.com:80`; `esc f4 tab enter` → out of scope.
- **Insertion / Quick Cast**: `ctrl+r alt+shift+r f9 enter`; `down×6 enter` New Cast; `enter×9` → Ritual `Quick Cast: New Cast` 256 results. `alt+shift+r f9 enter down×5 enter` from file. Save: `down×8 right enter`, repeat with `down×7` (list grew) → `Overwrite the saved Cast?`. No-checks: `enter`/`esc tab` ×9. Quick Cast menu: `esc ctrl+home right×14 shift+right×5 shift+f10 down×7` (landed on `Selection ▸`), `left up enter`.
- **Transmuter**: `ctrl+g u`, JWT text, `alt+t alt+t`, `alt+d`; `esc alt+t alt+d down×4 enter tab shift+f10` (menu was for Input), `esc tab shift+f10` (Output 1). Recipe: `alt+v down enter`, `enter enter`, `esc esc shift+f10`; palette Open/Save as/Edit recipe name/Copy share/Import/Export/Suggest/Add step: HMAC/New recipe/Add step: Base64 decode + `tab text:%%%`.
- **Comparer**: `ctrl+g c`; `ctrl+g t shift+f10 down×5 enter`, `k k shift+f10 down×5 enter`, `ctrl+g c`, `shift+f10`, `esc alt+w tab tab shift+f10`.
- **160x40**: `ctrl+r k ctrl+r`, palette `focus the rail`, `down`×7 → bench `GET /account` (status `Recast › Request`), `shift+f10` = editor menu; `esc f8 m a enter` → `Act on 2 marked · Group 2 items…`.
- **80x24**: Apprentice sheet + lens views; Recast cast + Cast Settings + Group; insertion dropdown + New Cast; Ritual results; Transmuter recipe + Add operation; Comparer; `resize 79 24` (stacked Recast), `resize 62 24` (stacked Comparer).

## 3. Friction log

**F-KC-01** `dead-end` · Apprentice `about` still has no way in. The palette row `What the question is about` runs and nothing opens. `tab` in the window does nothing.
```
┃ about  no selection attached          ┃
┃ [ Start ]  starts it at Tier 1 · ^P › Start the Apprentice ┃
```

**F-KC-02** `focus-unclear` · With the Apprentice window open, `?` help says `Here: global > proxy > history > list`. The Space menu opened over the window says `Traffic › Space`.

**F-KC-03** `layout-break` · The Space menu (`alt+;`) over the Apprentice window still lets the window's border show through the band. Three rows hang under App with no heading.
```
  Apprentice          0    v pipe…       on text     hooks…                 ┃
                                                     Traffic                ┃
                                                     mark response as A     ┃
                                                     compare with A    ━━━━━┛
```

**F-KC-04** `hidden-affordance` · `[ Halt ]` is drawn on the window rule, but `tab` cannot reach it. Once the Apprentice runs, the status line is cut to `Apprentice MCP server listening on 127.0.0.1:8072 · Tier 1 read… · ^G go to`, so no halt key is shown. I used `shift+f9` from memory.

**F-KC-05** `inconsistent-binding` · The Tier 3 panel still opens on `Plan` (bold+underline), not on the first tab `Run`. No hint names the tab keys.

**F-KC-06** `dead-end` · There is no `Start the Apprentice at Tier 2?` confirm. The palette row went straight to `Listening on 127.0.0.1:8072 · Tier 2 scope-caged send`.

**F-KC-07** `inconsistent-binding` · After `alt+i` the toast `✓ Sent to Ritual #1 · ^G go to` names no key to show it. The Recast toast says `Alt+Shift+R shows it`.

**F-KC-08** `focus-unclear` · The Ritual target field (`Target … ^L edit`) is drawn only in the Positions view, yet `ctrl+l` works from Payloads. My URL went into an invisible field. I found it only later, as `Target http://example.com:80` in Positions.

**F-KC-09** `focus-unclear` · Ritual template positions are marked only by a dark-red background (`area bg=#5f0000`, colour-only). The header says `Template · 6 §`, but no `§` appears in the text.

**F-KC-10** `inconsistent-binding` · Classic names remain: Ritual `The requests stay in Proxy › HTTP history`; Comparer items `#1 · Proxy #20 · request`; Recast `alt+t` toast `Target sends them`.

**F-KC-11** `dead-end` · No Recast tab menu (rename/duplicate/close others): `alt+v` lists items only, and `shift+f10` there just closes the list. The `Follow redirect?` modal never appears: the palette follows at once.

**F-KC-12** `focus-unclear` · A tab reopened with `alt+shift+t` shows the old attempts strip `attempts 1 200 2 200 3 200 4 ✗`, but the response pane says `No response yet · Appears after you send the request`.

**F-KC-13** `hidden-affordance` · The Group dialog still shows no hints of its own; the status line is just `Recast › Group │ Intercept off`. `[ Delete group ]` is 6 tabs away and has no key.

**F-KC-14** `layout-break` · The `Cast group?` body is cut off: `Nothing is sent unless you cast anyway; only these, as …`. The confirm appears only when a member is out of scope. An in-scope group casts with no confirm.

**F-KC-15** `focus-unclear` · `shift+f7` opens Cast Settings, but focus stays in Request; it takes `tab tab` to reach it. In the `opts` tab the status line still offers `e edit decoded · t transmute`.

**F-KC-16** `hidden-affordance` · The template picker is hard to find. Recast `alt+t` says `Only for tabs opened from a URL · Target sends them`. A Map service menu has no Recast row (only `Run ▸` with ffuf). Only an unseen path row offers `Request it in Recast`. The picker pop-up has no title.

**F-KC-17** `inconsistent-binding` · While `New Cast` is open, the status line says `Recast › New Cast`. While `Quick Cast from file` is open, it still says `Insertion mode · Tab next · Enter for checks · Esc leaves`. Their hints also differ: `Enter next field` vs `Enter runs · Tab next field`.

**F-KC-18** `hidden-affordance` · Saving a Cast adds a row under `Saved Casts`, so `New Cast…` moves from `down`×6 to `down`×7. A replayed path lands on the wrong row.

**F-KC-19** `hidden-affordance` · In the insertion dropdown, the checks moved into a submenu `Checks for path.segment · 4 ▸` (plus `Checks with recipe none ▸`). The checks are no longer listed in the dropdown, so running one takes an extra step.

**F-KC-20** `hidden-affordance` · The editor context menu has no letters (`Quick Cast…`, `Selection ▸`), so I had to count arrow presses. `down`×7 landed on `Selection ▸` and opened `Pipe to shell…` beside it.

**F-KC-21** `focus-unclear` · The Transmuter panel menu for `Output 1` (row 20) still draws at row 4. The first `tab` after picking a decode left focus on Input, so `shift+f10` opened the Input menu (`Send to the input   this is the input`).

**F-KC-22** `focus-unclear` · The recipe view has its own input: a JWT typed in `panels` is not there (`No input yet`). Nothing says the two views have separate inputs.

**F-KC-23** `no-keyboard-path` · The recipe share modal is unreachable. The context line shows `open save share`, but the palette `Copy recipe share string` only toasts `✓ Share string copied`.

**F-KC-24** `focus-unclear` · Rail (160 cols): moving the cursor onto a bench item focuses the Recast editor (`Recast › Request`), so `shift+f10` gives the editor menu. There is no bench menu by keyboard.

**F-KC-25** `layout-break` · At 80x24, the Apprentice sheet's status line loses `Enter start · z open · Esc hide` (`Temporary · Save project as… keeps it · ^G go to`). Recast loses `auto length`, Ritual chips lose `error match`, and the Ritual status is cut to `b vs b…`. At 79 cols, the open Cast Settings pane disappears from stacked Recast.

**F-KC-26** `hidden-affordance` · Recast `[ Cast ]` with an undefined `{{foo}}` sends anyway. Only afterwards does the header say `! vars not defined`.

**F-KC-27** `focus-unclear` · The status toast goes stale. Two casts later, Recast still shows `✓ Sent to Recast #1 · Alt+Shift+R shows it`. Recipe modals show `Transmuter › ↑↓ choose · …`, without the dialog's name.

## 4. Regressions (vs `ux-loop/iter-02/parts/nav-report-keyboard.C.md`)

Worse:
- Insertion dropdown: the checks moved into a `Checks for … ▸` submenu, so they are no longer visible at a glance and running one takes +1 action (F-KC-19).
- New: the Ritual target field can be edited from a view where it is not drawn (F-KC-08). The target line moved to the Positions view only.
- New: a reopened Recast tab shows stale attempts with an empty response (F-KC-12).

Better:
- Apprentice window: the first open now shows `Enter start · z open · Esc hide` (was F-KC-04). A `[ Halt ]` button is on the rule, and Traffic gets an `Apprentice ○ off · 0 new` chip.
- apprentice-window-connected: partial → yes (port free; `Listening … Tier 1`).
- Cast Settings `e` no longer moves focus to the request, so `t` opens Transmute selection (was F-KC-09).
- Follow redirect updates the context line to `GET /account` (was F-KC-12).
- Ritual: `6 requests` → 6 results, no doubled empty rows (was F-KC-14). The view switcher `Positions Payloads Options Results` is on row 1. The confirm dialogs' focused button now has a filled background (was fg colour only, F-KC-13).
- recast-cast-group-confirm: no → yes (shown for an out-of-scope member). recast-not-sent: no → yes. recast-template-picker: no → yes.
- New Cast form names itself in the status line (`Recast › New Cast`) (half of F-KC-17).
- Transmuter status shows `M-T view`, `M-D decode`, `M-E encode`: JWT/decode discovery went from palette to visible hint.
- Comparer: status `M-W words · M-B bytes` and a visible `Compare: Words Bytes …` bar (was F-KC-22). The list menu title now reads `#1 · Proxy #20 · request` (list-menu partial → yes).
- Unchanged: about menu, Tier 2 confirm, Tier 3 opens on Plan, Space menu over the window, Ritual colour-only §, tab menu, bench menu, recipe share, panel menu position, Group dialog hints, 79-col Cast Settings drop, classic names.
