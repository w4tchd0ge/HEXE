# Navigation report · keyboard-only · group C

Session `kbC`, keyboard only (no mouse events). Sections: Apprentice, Recast, Ritual, Insertion points and Quick Cast, Transmuter, Comparer.
Start view = Traffic list right after `harness start` (120x40, no row selected, status `0/20`).
"Way back" = Traffic list via `ctrl+g t` (2 actions) unless noted; it worked from every surface once overlays were closed with `esc`.
Raw log: `ux-loop/harness/run/kbC.log`.

## 1. Summary table

Action count = keys from a fresh launch (one `key` arg = one action).

| id | reached | actions | discovery | way back | 80x24 ok |
|---|---|---|---|---|---|
| apprentice-window | yes | 1 | help screen (`?` then filter `apprentice`) | yes, `esc` + `ctrl+g t` (3) | n/a (<100 is the sheet) |
| apprentice-sheet | yes | 1 (at 80x24) | help screen | yes (3) | yes |
| apprentice-window-off | yes | 1 | help screen | yes (3) | yes |
| apprentice-window-connected | partial | ~10 (new project + `alt+shift+a enter`) | visible hint (`[ Start ]`) | yes (3) | not rechecked |
| apprentice-window-halted | yes | +1 (`shift+f9`) | help screen | yes (3) | not rechecked |
| apprentice-window-tier2 | yes | +4 (palette `tier 2`) | visible hint ("started from the palette only") | yes (3) | not rechecked |
| apprentice-card-recipe | n/a | – | needs an MCP client handing work back | – | – |
| apprentice-card-note | n/a | – | needs an MCP client | – | – |
| apprentice-card-send | n/a | – | needs an MCP client at Tier 2 | – | – |
| apprentice-card-refusal | n/a | – | needs an MCP client | – | – |
| apprentice-about-menu | no | 40+ | palette `What the question is about` (ran, nothing shown) | – | – |
| apprentice-thread-switcher | n/a | – | needs local model driver | – | – |
| apprentice-prompt-states | n/a | – | needs local model | – | – |
| apprentice-remote-consent | n/a | – | needs remote model | – | – |
| apprentice-tier2-confirm | no | – | palette Start Tier 2 started immediately, no confirm shown | – | – |
| apprentice-import-recipe | n/a | – | needs recipe card | – | – |
| tier3-run-panel | partial | 4 (palette) | visible hint (window text "palette › Tier 3 run panel") | yes, `esc` (1) | yes |
| tier3-approvals | partial | +5 (`right`×5) | trial-and-error | yes | not rechecked |
| apprentice-lens | yes | 2 (`alt+shift+a z`) or `ctrl+g a` | visible hint (`z open`) | yes (2) | yes |
| apprentice-inbox | yes | 2 | visible hint | yes (2) | yes |
| apprentice-thread | yes | 3 | visible hint (`M-Right view`) | yes (2) | yes |
| apprentice-activity | yes | 4 | visible hint | yes (2) | yes |
| apprentice-cage | yes | 5 | visible hint | yes (2) | yes |
| apprentice-memory | yes | 6 | visible hint | yes (2) | not rechecked |
| apprentice-memory-proposal | n/a | – | needs memory files from an agent | – | – |
| apprentice-memory-confirms | n/a | – | needs memory files | – | – |
| apprentice-delete-handoffs | n/a | – | needs finished handoffs | – | – |
| recast | yes | 2 (`ctrl+g r`) | guessed (letter not visible in Go to menu) | yes (2) | yes |
| recast-empty | yes | 2 | guessed | yes (2) | not rechecked |
| recast-request | yes | 8 (`j`×6 `ctrl+r alt+shift+r`) | visible hint (empty-state `Ctrl+R Recast`; toast `Alt+Shift+R shows it`) | yes (2) | yes |
| recast-response | yes | 9 (+`ctrl+space`) | visible hint (status `^Space cast`) | yes (2) | yes |
| recast-stacked | yes | resize to 79 cols | n/a (width) | yes | yes at 79 |
| recast-in-flight | no | – | cast finishes in 0–4 ms; state never visible | – | – |
| recast-error | yes | ~14 (`ctrl+l`, edit target, cast) | trial-and-error | yes (2) | not rechecked |
| recast-attempts | yes | 10 (second cast) | visible | yes (2) | yes |
| recast-change-marks | yes | ~20 (edit body) | visible | yes (2) | not rechecked |
| recast-length-warning | partial | same | header shows `auto length`; no mismatch notice seen | yes | header text dropped at 80 cols |
| recast-withheld-vars | yes | ~30 (set variable + use + cast) | palette | yes (2) | not rechecked |
| recast-hook-note | n/a | – | needs a hooks.toml written outside the app | – | – |
| recast-rename | yes | 9 (`f2`) | palette | yes, `esc` (1) | not rechecked |
| recast-close-confirm | yes | 11 (edit + `ctrl+w`) | palette | yes, `esc` | not rechecked |
| recast-tab-menu | no | – | context menu `shift+f10` is the editor menu; no tab menu found | – | – |
| recast-template-picker | no | – | `alt+t` says "Only for tabs opened from a URL · Target sends them"; Map menus had no such row | – | – |
| recast-follow-redirect | partial | ~16 (POST /login, cast, palette `Follow redirect`) | visible (`[ Follow redirect ]` button) + palette | yes | not rechecked |
| cast-settings | yes | 9 (`shift+f7`) | palette | yes, `shift+f7` | yes |
| cast-settings-options | yes | 12 (`tab tab 4`) | palette (`4 in Cast Settings`) | yes | not rechecked |
| cast-settings-selection | yes | ~30 (select, `shift+tab`, `1`) | palette | yes | not rechecked |
| cast-edit-decoded | partial | +1 (`e`) | status hint `e edit decoded` | yes | – |
| cast-transmute-selection | yes | +1 (`t`) | status hint `t transmute` | yes, `esc` | – |
| recast-group-dialog | yes | 9 (`ctrl+f5`) | palette | yes, `esc` | yes |
| recast-group-bar | yes | +1 (`enter`) | trial-and-error (no hint in dialog) | yes | not rechecked |
| recast-cast-group-confirm | no | – | `shift+f5` cast a 1- and 2-member in-scope group with no confirm | – | – |
| recast-group-delete | yes | +7 (`tab`×5 `enter`) | trial-and-error (tab order invisible) | yes, `esc` | – |
| recast-not-sent | no | – | group with a bad member was refused as a whole (`✗ Not cast · …`), no per-member `not sent` | – | – |
| recast-bench-menu | no | – | 160 cols: rail focus via palette; `up` onto a bench item opens Recast and `shift+f10` gives the editor menu | – | – |
| recast-marked-menu | yes | ~14 at 160x40 (`f8 m`, `space`, `a`, `enter`) | visible hint (status `Space mark · Enter act · a all`) | yes | n/a (needs rail) |
| ritual | yes | 9 (`j`×6 `alt+i ctrl+g i`) | palette (`i in Go to menu`) | yes (2) | yes |
| ritual-template | yes | +1 (`alt+u`) | visible hint (`Alt+U marks every parameter`) | yes | yes |
| ritual-positions | yes | 9 | visible | yes | yes |
| ritual-payloads | yes | +1 (`alt+right`) | visible hint (`M-Right view`) | yes | yes |
| ritual-oracle-payloads | yes | +~8 (`down`, `right`×6) | trial-and-error | yes | not rechecked |
| ritual-options | yes | +1 | visible hint | yes | not rechecked |
| ritual-out-of-scope | yes | ~25 (`ctrl+l`, port change, `f4`, confirm replace) | visible | yes, `esc` | not rechecked |
| ritual-results | yes | ~18 (payload, `f4`) | visible hint (`▶ Start F4`) | yes (2) | yes |
| ritual-results-menu | yes | +1 (`shift+f10`) | help screen | yes, `esc` | not rechecked |
| ritual-results-marked | yes | +3 (`m j m`) | menu row `Mark as A … m` | yes | not rechecked |
| ritual-quick-cast-results | yes | ~22 (insertion → New Cast → Run) | visible | yes (2) | not rechecked |
| insertion-mode | yes | 9 (`j`×6 `ctrl+r alt+shift+r f9`) | visible hint (Cast Settings `F9 reveals them`) | yes, `esc` | yes |
| insertion-dropdown | yes | 10 (`enter`) | visible hint (status `Enter checks`) | yes, `esc` | yes |
| insertion-no-checks | no | 27 | every one of the 9 points has checks in the example | – | – |
| quick-cast-menu | yes | ~28 (select text, `shift+f10`, `Quick Cast…`) | context menu | yes, `esc` | not rechecked |
| quick-cast-new | yes | 17 (dropdown `New Cast…`) | visible row | yes, `esc` | yes |
| quick-cast-from-file | yes | 16 | visible row | yes, `esc` | not rechecked |
| quick-cast-proposed | n/a | – | needs Apprentice proposal | – | – |
| quick-cast-overwrite | yes | ~40 (save once, repeat with same name) | trial-and-error | yes, `esc` | – |
| transmuter | yes | 2 (`ctrl+g u`) | palette (`u in Go to menu`) | yes (2) | yes |
| transmuter-jwt | yes | +3 (type JWT, `alt+t alt+t`) | palette | yes | not rechecked |
| transmuter-decode-picker | yes | +1 (`alt+d`) | palette | yes, `esc` | yes |
| transmuter-panel-menu | yes | +1 (`shift+f10`) | help screen | yes, `esc` | not rechecked |
| recipe-view | yes | 4 (palette `Recipe view`) | palette only | yes (2) | yes |
| recipe-add-operation | partial / yes at 80 | 5 | visible hint (`Enter add step`) | yes | yes (a modal `┏ Add operation · 146` only at 80 cols; at 120 it is the `Operations` pane) |
| recipe-step-menu | yes | ~10 | help screen | yes, `esc` | not rechecked |
| recipe-suggest | partial | 4 (palette `Suggest recipe (Magic)`) | palette | yes, `esc` | not rechecked |
| recipe-open | yes | 4 (palette) | palette (empty-state text) | yes, `esc` | not rechecked |
| recipe-save-as | yes | 4 (palette) | palette | yes, `esc` | not rechecked |
| recipe-details | yes | 4 (palette) | palette | yes, `esc` | not rechecked |
| recipe-share | no | – | palette has only `Copy recipe share string` (toast `Share string copied`) | – | – |
| recipe-export | yes | 4 (palette) | palette | yes, `esc` | not rechecked |
| recipe-import | yes | 4 (palette) | palette | yes, `esc` | not rechecked |
| recipe-hmac-key | yes | ~8 (palette `Add step: HMAC`) | palette | yes | not rechecked |
| recipe-failed | yes | ~20 | trial-and-error | yes | not rechecked |
| comparer | yes | 2 (`ctrl+g c`) | guessed | yes (2) | yes |
| comparer-list-menu | partial | ~22 (2× Send to Comparer, `shift+f10`) | help screen | yes, `esc` | not rechecked |
| comparer-diff-menu | yes | +3 (`tab tab shift+f10`) | help screen | yes, `esc` | not rechecked |
| comparer-stacked | yes | resize to 62 cols | n/a (width) | yes | yes |

Counts: yes 63, partial 9, no 10, n/a 13 (95 ids).

## 2. Path per surface (from the harness log, grouped)

- **Apprentice window**: `key alt+shift+a`. First tried `?` + `text:apprentice` to find it. `enter` on `[ Start ]` in the example project → "Apprentice unavailable in the example project".
- **Connected / halted / Tier 2**: `ctrl+p text:new project enter`, `text:kbtest enter`, `y` (switch), `enter` (keep lens), `alt+shift+a`, `enter` → `Tier 1 read-only · local` (no `N connected` because no client). `shift+f9` → `Halted at …`. `ctrl+p text:tier 2 enter` → `Tier 2 scope-caged send · local`, no confirm.
- **About menu**: tried `tab`, `?` filter `about` (no keys match), palette `What the question is about` + `enter` (nothing opens, Apprentice off and on), `alt+;` (opens Space menu). Unreached.
- **Tier 3 panel**: `ctrl+p text:tier 3 run panel enter`; `right`×5 → Approvals (`nothing waiting`).
- **Lens**: `alt+shift+a z`; `alt+right`×4 for thread/activity/cage/memory. Also `ctrl+g a`.
- **Recast**: `ctrl+g r` (empty). With an item: `j`×6 `ctrl+r alt+shift+r`; `ctrl+space` casts. Edit: `down`×9 `text:hello`; `text:{{foo}}`. Rename `f2`; close confirm `alt+shift+t text:x ctrl+w`. Cast Settings `shift+f7`, `tab tab 4`. Group `ctrl+f5 enter`, `shift+f5`; delete: `ctrl+f5 tab`×6… `enter`. Redirect: Traffic row 4, `ctrl+r alt+shift+r ctrl+space`, palette `follow redirect`. Error: `ctrl+l backspace…` → target `https://1:443`, cast. Variables: select `account`, palette `Set variable from selection`, `text:acc enter`, `ctrl+end text:{{acc}}`, cast → `! {{acc}} not filled`.
- **Ritual**: `j`×6 `alt+i` then `alt+shift+i` (went to Held, wrong) → palette `go to ritual` → `ctrl+g i`; `alt+u`; `alt+right`; `down right`… Oracle; `right down enter text:aaa enter esc alt+right f4`; `shift+f10`; `m j m`; `ctrl+l backspace text:5 enter f4 tab enter` → out-of-scope dialog.
- **Insertion / Quick Cast**: `j`×6 `ctrl+r alt+shift+r f9 enter`; `down`×6 `enter` (New Cast…); Save `config` + Run; repeat → overwrite. `down`×6 on the second list → from file. Quick Cast menu: `ctrl+home right`×14 `shift+right`×4 `shift+f10`, `Quick Cast…`. No-checks: `tab` through 9 points with `enter`/`esc` each.
- **Transmuter**: `ctrl+g u`, type JWT, `alt+t alt+t`, `alt+d down×4 enter`, `shift+f10`; palette `Recipe view`, `Add step…`, `Suggest recipe`, `Open/Save as/Edit name/Export/Import`, `Add step: HMAC`, `Add step: Base64 decode`×2.
- **Comparer**: `ctrl+g t j shift+f10 down×6 enter` (Send to Comparer (response)), again for row 6, `ctrl+g c alt+w`, `shift+f10`, `tab tab shift+f10`.
- **80x24**: replayed apprentice sheet + lens, Recast + Cast Settings + Group, Ritual results, insertion dropdown + New Cast, Transmuter + recipe view, Comparer; `resize 79 24` for stacked Recast, `resize 62 24` for stacked Comparer.

## 3. Friction log

**F-KC-01** `hidden-affordance` · Go to menu letters are not visible without colour.
```
┃▸ Traffic              20     Recast                  ┃
┃  Ritual …                    Transmuter              ┃
┃  k Start the tutorial                                ┃
```
Expected a visible letter per row (like `k`); lens and tool rows show none, so `r`/`i`/`u`/`c` had to be guessed or read from the palette.

**F-KC-02** `inconsistent-binding` · `alt+shift+r` goes to Recast but `alt+shift+i` goes to Held, not Ritual; the Send-to-Ritual toast has no "shows it" hint (Recast's does: `Sent to Recast #1 · Alt+Shift+R shows it` vs `✓ Sent to Ritual #1`).

**F-KC-03** `dead-end` · Apprentice palette "What the question is about" does nothing (off, Tier 1 and Tier 2); the `about` row has no key and help filter `about` finds nothing.

**F-KC-04** `dead-end` · `[ Start ]` in the example project only says `Apprentice unavailable in the example project. See the log.` + `[ Retry ]`; no way to start or explain the next step inside the app (had to create a new project).

**F-KC-05** `focus-unclear` · While the Apprentice window is open, the status line says `Apprentice` but help says `Here: global > proxy > history > list`.

**F-KC-06** `focus-unclear` · Active view in context-line view switchers (Apprentice `inbox thread activity cage memory`, Tier 3 `Run Plan … Approvals`, Cast Settings `sel req resp opts`, Ritual `Positions Payloads Options Results`) is colour-only.

**F-KC-07** `modal-trap`-like data loss · Ritual: `f4` → `Replace 6 results?` → `Start attack` → `Attack a host out of scope?` → `esc`: the old 6 results are already gone (`0/0 · idle`).

**F-KC-08** `hidden-affordance` · Target field (`ctrl+l`, Recast and Ritual) opens with the whole URL selected, invisibly; one `backspace` wipes it, and typing `1` gave `https://1:443`.
```
Target https://5:443                         ^L edit
```

**F-KC-09** `inconsistent-binding` · Undefined `{{foo}}` was sent literally with no notice (`Content-Length: 12`, `hello{{foo}}`), while a defined `{{acc}}` showed `! {{acc}} not filled` in the header.

**F-KC-10** `focus-unclear` · Cast Settings `sel` shows the selection of the last pane `tab` passed through (Response, `\x0d\x0aSer`), not the Request selection I made; `esc` from Cast Settings returns focus to Response, not Request.

**F-KC-11** `focus-unclear` · Group dialog `tab` order invisible: after `Cookies for …` five `tab`s show no marker anywhere (buttons focus is colour-only); I had to count to reach `[ Delete group ]`. The dialog has no status hints (status shows editor `Ln 4, Col 1 · 40/40 B`).

**F-KC-12** `dead-end` · No `Cast group?` confirm appeared for in-scope groups (1 and 2 members), and no `Follow redirect?` modal (button + palette follow at once). Recast tab menu (rename/duplicate/close others) not found by keyboard; `shift+f10` is the editor menu.

**F-KC-13** `no-keyboard-path` · Recipe share modal: the palette only offers `Copy recipe share string` (toast `✓ Share string copied`); in a terminal without OSC 52 the string is never visible.

**F-KC-14** `inconsistent-binding` · New Cast form: `Enter next field · Shift+Tab back`; Quick Cast from file: `Enter runs · Tab next field`. Same family of forms, opposite meaning of Enter.

**F-KC-15** `hidden-affordance` · Recipe view has no key, only the palette; `alt+right` (view switcher elsewhere) does nothing in Transmuter panels. At 120 cols "Add step" focuses an `Operations` pane; the `┏ Add operation · 146` modal only exists at 80 cols.

**F-KC-16** `focus-unclear` · Ritual template says `Template · 6 §` but no `§` markers are visible in the text; Comparer diffs show no mark on differing lines (`Content-Length: 605` vs `581`), colour only.

**F-KC-17** `inconsistent-binding` · Mode menu says Ritual results `Mark rows · this list has no marks`, yet `m` marks rows A/B there (`Results · 2 marked`).

**F-KC-18** `focus-unclear` · Rail (160 cols): rail cursor invisible; `j` moves into Apprentice and `k` then does nothing; `up` onto a bench item switches to Recast and hands focus to the editor, so no bench menu. In Mark rows, `up` did not move the bench cursor (`space` unmarked the same item).

**F-KC-19** `layout-break` · At 79 cols the stacked Recast drops the open Cast Settings pane; at 80 cols the Ritual progress bar and the Request header's `auto length` disappear; Comparer toolbar loses `Removed Added`.

**F-KC-20** `inconsistent-binding` · Lens shell text still uses classic names: Comparer items `Proxy #6 · response`, Ritual dialog `The requests stay in Proxy › HTTP history`. Switch-project dialog names proxy `127.0.0.1:46377` while the context line said `127.0.0.1:9004`.

**F-KC-21** `focus-unclear` · Transmuter panel menu (`shift+f10` on Output 1, row 20) draws at the top-left (row 4), far from the panel it acts on.
