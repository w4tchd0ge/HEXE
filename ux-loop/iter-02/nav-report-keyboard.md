# Navigation report — keyboard only — iter-02

Merged from three testers (groups A/B/C), each a fresh agent on its own harness session. Parts kept in `parts/`.

---

## Group A

## Navigation report: keyboard only, group A (session kbA2), iteration 2

Tester: keyboard only. Sections: Global chrome, First run / startup, Global overlays and menus,
Traffic lens, Held lens, Message views, Settings, Tutorial and tips.
Default start is 120x40 (`start`, onboarding seeded, example project). The action count is the number of keys sent
after a fresh launch; a `text:...` typing counts as 1. "Way back" means back to the Traffic list as it is right after
start. External requests (curl through the proxy) are marked `+curl` and are not counted.
Help (`?`) is now searchable: typing filters the keys. I used it instead of paging.

### 1. Summary table

| id | reached | actions | discovery | way back (actions) | 80x24 ok |
|---|---|---|---|---|---|
| context-line | yes | 0 | visible | yes, 0 | yes (chips `static scope` show at 80, not at 120) |
| status-line | yes | 0 | visible | yes, 0 | yes (quit dialog: hints cut) |
| rail | partial | 0 (160 cols) | visible | yes, 0 | n/a (≥150 only). `Tab`/`Shift+Tab` still cycle list → request → response and never reach the rail |
| rail-bench | yes | 0 (160 cols) | visible | yes, 0 | n/a |
| toast | yes | 3 (`space y enter`) | visible letter in Space menu | yes, 0 | yes. It shows in the status line, not as a bottom-right popup |
| too-small | yes | 1 (`resize 50 14`) | n/a | yes, resize | n/a |
| lens-default-note | yes | 1 (`start --no-example`, `enter`) | visible | yes, Enter (1) | yes |
| startup-open-project | yes | 0 (`--first-run --no-example`) | visible | yes, Enter | yes |
| walkthrough-authorized | yes | 1 | visible | yes | yes |
| terminal-choice | yes | 2 | visible | yes | yes. Still `(best guess)`, not `(detected)` |
| colours-choice | yes | 3 | visible | yes | yes |
| tutorial-question | yes | 4 | visible | yes | yes |
| walkthrough-certificate | yes | 6 (`down enter`) | visible | yes | yes |
| walkthrough-proxy | yes | 7 | visible | yes | yes |
| walkthrough-check | yes | 8 (+curl shows `seen`) | visible | yes, Enter (9) | yes |
| command-palette | yes | 1 (`ctrl+p`) | status hint | yes, Esc | yes |
| help-overlay | yes | 1 (`?`) | status hint | yes, Esc | yes |
| go-menu | yes | 1 (`ctrl+g`) | status hint | yes, Esc | yes |
| mode-menu | yes | 1 (`f8`) | status hint | yes, Esc | yes |
| space-menu | yes | 1 (`space`) | status hint | yes, Esc | yes |
| space-menu-act-marked | yes | 4 (`f8 m space alt+;`) | status hint in Mark rows (`M-; menu`) | yes, Esc Esc | yes |
| go-to-id-prompt | yes | 2 (`space g`) | visible letter (underlined now) | yes, Enter/Esc | yes |
| quit-dialog | yes | 1 (`ctrl+q`) | status hint | yes, Esc | yes |
| context-menu-editor | yes | 2 (`tab shift+f10`) | help screen | yes, Esc | yes |
| context-menu-convert-sub | yes | 15 (`ctrl+r alt+shift+r shift+end shift+f10 end` 9×`up` `right`) | trial-and-error | yes, Esc Esc `ctrl+g t` | not retried |
| pivot-menu-section | yes | 1 (`.` or `shift+f10`) | status hint `. pivot` | yes, Esc | yes |
| pivot-popup | yes | 1 (`.`); Map node `ctrl+g m .` (3) | status hint | yes, Esc | yes. Title is `request #20` / `127.0.0.1`, not `Pivot · …` |
| copy-as-menu | yes | 2 (`space y`) | visible letter | yes, Esc | not retried |
| recipe-apply-menu | yes | 11 (`tab shift+end shift+f10` 6×`down` `right down enter`) | trial-and-error | yes, Esc | not retried |
| recipe-preview | yes | 12 (+`enter`) | trial-and-error | yes, Esc | not retried |
| pipe-to-shell-prompt | yes | 4 (`tab shift+end alt+; v`) | Space menu row | yes, Esc | not retried |
| variables-view | yes | 3 (`ctrl+p text:variables enter`); Space menu by arrows 8 | palette | yes, Esc | not retried |
| set-variable-prompt | yes | 5 (`tab shift+end ctrl+p text:set variable enter`) | palette | yes, Esc | not retried |
| hooks-menu | yes | 3 (`ctrl+p text:hook enter`) | palette | yes, Esc | not retried |
| entity-tags-dialog | yes | 5 (`ctrl+g m ctrl+p text:add a tag enter`) | palette | yes, Esc `ctrl+g t` | yes |
| entity-note-dialog | yes | 5 (`ctrl+g m ctrl+p text:edit the note enter`) | palette | yes, Esc `ctrl+g t` | not retried |
| scry-side-by-side | yes | 4 (`shift+f12 k k ctrl+f12`) | Space menu row `mark response as A` + help | yes, Esc | partial: opens Unified at 80 |
| scry-unified | yes | 5 (+`u`) | in-overlay hint | yes, Esc | yes |
| scry-identical | yes | 8 (`k k shift+f12 space g text:10 enter ctrl+f12`) | trial-and-error | yes, Esc | not retried |
| project-picker-open | yes | 3 (palette) | palette | yes, Esc | not retried |
| project-picker-new | yes | 3 (palette) | palette | yes, Esc | not retried |
| project-save-as | partial | 4 in a temporary project (`enter`, lens note `enter`, `ctrl+p text:save project enter`) | palette | yes, Esc | yes. A `Save project as` picker, not a `Save project as?` modal. Quitting a temporary project does not ask either |
| project-switch-confirm | yes | 5 (`ctrl+p text:new project enter text:proj1 enter`) | palette | yes, Esc | not retried |
| close-example-confirm | yes | 2 (`ctrl+g y`) | visible letter | yes, Esc | yes |
| traffic-lens | yes | 0 | visible | – | yes |
| traffic-proxy-list | yes | 0 | visible | – | yes |
| traffic-all-list | yes | 2 (`alt+v enter`) | help screen (search "view"); Space menu `views…` | yes, `alt+shift+h` (1) | not retried |
| traffic-sockets-list | partial | 1 (`alt+shift+w`) or 4 (`alt+v down down enter`) | view menu | yes, `alt+shift+h` | not retried. No WebSocket rows, so no `▸ WebSockets history · N` |
| traffic-socket-message | n/a | – | – | – | no WebSocket traffic in the example |
| traffic-filter-field | yes | 1 (`/`) | status hint | yes, Esc | yes |
| traffic-chip-filters | partial | 5 (`ctrl+p text:4xx down enter`) | palette | yes, `x` | 120: no chip and nothing names the filter |
| traffic-body-search | yes | 2 (`space ;`) | visible letter | yes, Esc | not retried |
| traffic-peek | yes (80x24) | 1 (`v`) | status hint `v peek` | yes, `v` | yes |
| traffic-exchange-preview | yes | 0 (row 20 is now selected at start) | visible | yes, 0 | n/a |
| traffic-exchange-open | yes | 1 (`enter`) | status hint | yes, Esc (1) | yes |
| traffic-row-menu | yes | 1 (`shift+f10` / `.`) | status hint `. pivot` | yes, Esc | yes |
| traffic-header-menu | yes | 1 (`shift+f6`) | row menu `Columns and sort… Shift+F6` | yes, Esc | yes |
| traffic-crumb-menu | yes | 3 (`ctrl+p text:folded enter`) | palette | yes, Esc | not retried |
| traffic-delete-confirm | yes | 1 (`delete`) | row menu / help | yes, Esc | yes |
| traffic-comment-edit | yes | 1 (`c`) | row menu | yes, Esc / Enter | yes |
| traffic-mark-rows | yes | 2 (`f8 m`) | visible menu letter | yes, Esc | yes |
| logger-clear-confirm | yes | 5 (`alt+v enter ctrl+p text:clear the log enter`) | palette | yes, Esc | not retried |
| logger-paused | yes | 3 (`alt+v enter p`) | help screen | yes, `p` | not retried. Shows a `paused` chip; `resume  clear…` not drawn |
| held-lens | yes | 2 (`ctrl+g h`) | Go menu | yes, `ctrl+g t` | yes |
| held-off | yes | 2 | visible | yes | yes |
| held-waiting | yes | 3 (`ctrl+t`) | in-view hint | yes | not retried |
| held-request | yes | 3 +curl | in-view hint | yes, `ctrl+f` | yes |
| held-response | yes | 7 (`ctrl+g h ctrl+t ctrl+p text:intercepting responses enter` +curl `ctrl+f`) | palette | yes, `ctrl+f` | not retried |
| held-ws-message | n/a | – | – | – | no WebSocket source |
| held-editor-menu | yes | 4 +curl (`… shift+f10`) | help screen | yes, Esc | yes |
| held-leave-confirm | no | – | – | – | `ctrl+g t` with 1 pending leaves without a prompt. `ctrl+t` with 1 pending turns intercept off and clears it silently |
| message-editor | yes | 1 (`enter`) | status hint | yes, Esc | yes. Status shows only `1:1`, no `Ln N, Col N · N/N B` |
| message-brief | yes | 4 (`enter ctrl+p text:brief enter`) | palette | yes | yes (the peek uses brief) |
| message-raw | yes | 1 (default) | visible | yes | yes |
| message-hex | yes | 4 (`… text:view: hex`) | palette | yes | not retried |
| message-render | yes | 3 (`enter tab alt+r`) | help screen (search "render") | yes, `alt+r` | not retried |
| render-states | no | – | – | – | `F6` cycles HTML text / source / decoded body only. No unavailable engine shows |
| message-truncated | n/a | – | – | – | no big body |
| settings | yes | 2 (`ctrl+g e`) | Go menu | yes, `ctrl+g t` | partial: `Project`/`Files` cut at 24 rows |
| settings-section | yes | 3 (`ctrl+g e m`) | visible letter (underlined now) | yes | yes |
| settings-readonly-sections | yes | 2 | visible | yes | partial (cut) |
| settings-problems | n/a | – | – | – | no config problems in a fresh config |
| settings-keymap | yes | 3 (`ctrl+g e y`) | visible letter | yes | status line overlaps at both sizes |
| settings-wordlists | yes | 3 (`ctrl+g e w`) | visible letter | yes | not retried |
| settings-apprentice | yes | 3 (`ctrl+g e a`) | visible letter | yes | not retried |
| settings-guard | yes | 6 (`ctrl+g e p down down space`) | visible `asks` | yes, Esc | not retried |
| settings-api-key-remove | no | ~14 (with `HEXE_KEYCHAIN=memory`) | – | – | the key could not be stored: `✗ API key not saved · no model endpoint is configured`, although the endpoint had just been saved |
| settings-secret | yes | 9 (`ctrl+g e l down down v enter text enter v`) | visible `v show` | yes | not retried |
| tutorial-forget-confirm | yes | 5 (`ctrl+g e h end enter`) | visible button | yes, Esc | not retried |
| tutorial-map | yes | 5 (`ctrl+g k esc esc ctrl+g k`) | toast `Ctrl+G k continues` | yes, Esc | not retried |
| tutorial-callout | yes | 2 (`ctrl+g k`) | visible Go menu letter | yes, Esc (sometimes 2) | n/a (strip instead) |
| tutorial-strip | yes (80x24) | 2 (`ctrl+g k`) | visible | yes, Esc | yes, but the chapter name and leads count are cut off |
| tutorial-not-yet | yes | 5 (`ctrl+g k enter enter enter`) | – | yes | not retried |
| tutorial-last | yes | 26 (`ctrl+g k`, then 8× `ctrl+p text:skip this chapter enter`) | palette (trial-and-error) | yes, Esc | not retried |
| practice-tasks | yes | 2 (`ctrl+g b`) | visible letter | yes, Esc | not retried |
| first-visit-tour | yes | first-run setup (9) + `ctrl+g u` | – | yes, any key | not retried |
| live-tip | yes | first-run (9, Live tips) +curl + `backtab j tab shift+end` | – | yes, any key | not retried |
| example-restart-confirm | no | – | – | – | Tutorial map `[ Start over ]` has no key (`Tab` and the arrows keep `[ Continue ]`). The palette's `Open example project` says `This is the example project` |

Counts (98 ids): **yes 86, partial 4, no 4, n/a 4**.

### 2. Path per surface (harness syntax; each from `harness --session kbA2 start` unless noted)

- **Global chrome:** `start --cols 160 --rows 40` shows the rail. `key tab`, `key backtab` ×3 cycle list/request/response only. Toast: `key space y` → `┏ Copy as`, `key enter` → status `Copied URL · via terminal (OSC 52)`. too-small: `resize 50 14`. Lens note: `start --no-example`, `key enter` (Temporary project) → `┏ The lens shell is now the default`. Last iteration this note never appeared with `--first-run --no-example`. It does appear with `--no-example` when onboarding is seeded.
- **First run:** `start --first-run --no-example`, then `key enter` → walkthrough 1, `enter` → `Your terminal`, `enter` → `Your colours`, `enter` → `Welcome to HEXE`, `down enter` → 2 of 4, `enter` → 3 of 4, `enter` → 4 of 4. A `curl -x 127.0.0.1:8080` turns `Browser` into `✓ first request seen`. `enter` → main view.
- **First-visit tour:** after first run (Live tips), `key ctrl+g u` → `┏ Tour · Transmuter` (`[ OK ]` `[ Don't show again ]`, "any key carries on"). `ctrl+g m`, `s` and `j` showed tours for Map, Signals and Jobs.
- **Live tip:** after first run, send one request with curl, then `key backtab j` and `key tab shift+end` → band `─ Tip ─` with `Select bytes and Cast Settings decodes them. Press palette › Pivot (next actions) to pivot on them.`, `[ OK ] [ Don't show again ]`, `^P palette › Don't show again`. Right after first run, the first `j` did not select the single row (`0/1`); `backtab j` did.
- **Overlays:** `key ctrl+p`, `?`, `ctrl+g`, `f8`, `space`, `ctrl+q`. Act on marked: `key f8 m`, `key space k space`, `key alt+;` → `Act on 2 marked`. Go to id: `key space g`, `'text:13' enter`.
- **Editor menu / convert / recipe:** `key tab shift+f10` → the editor menu, which starts with the pivot section (`Related`, `Enrich`). Convert in Traffic is `read-only`. In Recast: `key ctrl+r`, then the toast `Sent to Recast #1 · Alt+Shift+R shows it`, then `key alt+shift+r shift+end shift+f10`, then down to `Convert selection ▸` and `right` → `URL-decode / URL-encode key characters / Base64-…`. A letter in the menu jumps (`c` → `Create finding from this`), but not to `Convert`. Recipe: in Traffic, `key tab shift+end shift+f10`, 6×`down` (`Selection ▸`), `right` → `Pipe to shell… / Transmute with recipe… / Set variable…`, `down enter` → `┏ Transmute 45 B with`, `enter` → `┏ Recipe url-encode · 45 B → 65 B`. `Transmute selection…` (last row of the Recast menu) opens a different dialog, an operation picker.
- **Pipe:** `key space v` on a list row → `pipe to shell… · open the message first`. `key tab shift+end alt+; v` → `━ Pipe to shell`.
- **Variables / hooks / tags / note / projects:** palette as in the table. `ctrl+p text:note` ranks `Oracle: Edit payload note` first; `text:edit the note` works. Tagging a Traffic row still answers `Can't tag this · not a host, service, endpoint or param`.
- **Scry:** `key shift+f12` (status `A set · ^F12 compare`), `key k k ctrl+f12`, `key u`.
- **Traffic views:** `key alt+v` → view menu `all / ✓ proxy Alt+Shift+H / sockets Alt+Shift+W`, `enter` → `Traffic ▾ all ▾ · Proxy`. Header menu: `key shift+f6` (named in the row menu). Crumb: `ctrl+p text:folded enter` → `Show column Host / Copy 127.0.0.1:…`. Chip: `ctrl+p text:4xx` ranks `Ritual: Toggle results filter: 4xx` first, and `enter` jumped to Ritual. `down enter` is needed for the Proxy filter.
- **Held:** `key ctrl+g h ctrl+t`, curl through `127.0.0.1:8080`, `key shift+f10`. Responses: `ctrl+p text:intercepting responses enter`, curl, `ctrl+f`.
- **Message views:** `key enter`, `ctrl+p text:brief enter`, `ctrl+p 'text:view: hex' enter`, `key tab alt+r`, `key f6`.
- **Settings:** `key ctrl+g e` then a section letter. Fields take focus, so press `backtab` before the next letter. Guard: `p down down space`. Secret: `backtab l down down v`, `enter text:secret99 enter`, `v`.
- **Tutorial:** `key ctrl+g k`, then `enter`×3 → `Not yet · ↑ moves the selection in the list`. The first `esc` only clears the note; the second `esc` → `Tutorial paused · Ctrl+G k continues`; `ctrl+g k` → map. Last card: `ctrl+p 'text:skip this chapter' enter`, once per chapter (8 times) → `┏ Tutorial complete`.

### 3. Friction log

- **F-KA-01** `no-keyboard-path`. Tutorial buttons `[ Show me ] [ Next ] [ Back ] [ Skip ]` show no key, and the status line shows only `Esc leave`. The palette has `Tutorial: skip this chapter`, `show me`, `previous step`, but a callout never mentions them.
  ```
   ┃ [ Show me ]                     [ Next ]  [ Back ]  [ Skip ] ┃
   Tutorial │ Recording the example session…            Esc leave
  ```
  Expected a key per button. Reaching the last card took 26 actions through the palette.
- **F-KA-02** `no-keyboard-path`. In the tutorial map, `Tab`, `Shift+Tab`, `→`, `↓` and `End` keep `[ Continue ]` filled. `[ Start over ]` and `[ Close ]` can't be reached, so `example-restart-confirm` can't either.
- **F-KA-03** `inconsistent-binding`. The live tip text names the wrong things: `Select bytes and Cast Settings decodes them. Press palette › Pivot (next actions) to pivot on them.` A key placeholder reads as `palette ›`, and "Cast Settings" appears where a decoder is meant. The Settings › Tutorial list repeats `Select bytes: Cast Settings decodes them.`
- **F-KA-04** `dead-end`. Typing `4xx` into the palette ranks `Ritual: Toggle results filter: 4xx` first. Enter took me out of Traffic into Ritual, with no warning.
- **F-KA-05** `hidden-affordance` / `focus-unclear`. At 120, after the 4xx filter the context line reads `Traffic ▾ proxy ▾ · GET · 127.0.0.1:9005  4 of 20 flows`. There is no chip, `/ filter…` is gone, and nothing names the active filter (same as iter-01).
- **F-KA-06** `inconsistent-binding`. In an opened read-only message, `?` and `space` still toast `Read-only message`. The toast then stays in the Settings status line after `ctrl+g e`, at 80x24.
- **F-KA-07** `dead-end`. Leaving Held with 1 pending gives no `Leaving denies…` prompt. `ctrl+t` with 1 pending turns intercept off, `0 pending`, with no question.
- **F-KA-08** `dead-end`. Settings › Apprentice: the endpoint was saved (`✓ Saved Model endpoint`) and `Use API key [x] on`, yet the key entry answered `✗ API key not saved · no model endpoint is configured`. The row then read `not set · Use API key is off` while the box still showed `[x] on`.
- **F-KA-09** `layout-break`. The Settings › Keymap status line overlaps: `↓ 887 mRight next · ^G go to` at 120 and `3 more Right next` at 80.
- **F-KA-10** `focus-unclear`. Settings section letters stop working once fields take focus; a second letter needs `backtab` first. The letter hints are now underlined, but vanish from the list while it is unfocused.
- **F-KA-11** `inconsistent-binding`. Oracle Token: the row says `v hide` while the status line says `v show`. After `enter text enter` the secret is shown in clear (`• secret99`) until `v`.
- **F-KA-12** `hidden-affordance`. The view menu `Alt+V` appears in no status hint in the Traffic list, and the Space menu row `views…` has no letter. I found it by searching help for "view". In an opened message `Alt+V` opens the Traffic views, not brief/raw/hex; those still need the palette (`View: brief`).
- **F-KA-13** `inconsistent-binding`. The context line differs per view. Proxy and all read `Traffic ▾ proxy ▾` (a menu); sockets reads `Traffic ▾ all  proxy  sockets` inline. The sockets empty state says `Alt+Shift+H HTTP history`.
- **F-KA-14** `inconsistent-binding`. Classic names remain in lens copy: `Select one in HTTP history`, `Requests show up in Proxy › HTTP history. Set the scope in Target`, `Clear the log? … leaves the Logger / Proxy history`.
- **F-KA-15** `hidden-affordance`. The menu letter jump matches the first letter but not the target: `c` in the Recast editor menu goes to `Create finding from this`, and `Convert selection` takes 9–15 arrows. The Held editor menu still has no `Selection ▸` submenu.
- **F-KA-16** `inconsistent-binding`. Two transform dialogs: `Selection ▸ Transmute with recipe…` → `Transmute N B with`, and `Transmute selection…` → an operation picker titled `Transmute selection`.
- **F-KA-17** `hidden-affordance`. The Space menu `v pipe… on text` on a list row answers `open the message first`, even though the preview shows the message.
- **F-KA-18** `layout-break`. At 80x24 the tutorial strip `Someone browsed the Acme demo shop… [ Show me ] [ Next ] [ Back ] [ Skip ]` drops the chapter name and `leads found N of 3`.
- **F-KA-19** `focus-unclear`. Leaving an opened exchange with Esc clears the right column's header (`#20 · proxy · time` is gone from row 0) until the selection moves.
- **F-KA-20** `inconsistent-binding`. The Forget-tutorial dialog still says `Y or Tab, Enter forgets · Enter or Esc stays`: Enter appears on both sides.
- **F-KA-21** `inconsistent-binding`. The demo target's port changes on every launch (`:9000`–`:9005`), and the Enrich row then says `this host also has 9005 tcp open`. The Go menu still reads `k Start the tutorial` while the toast says `Ctrl+G k continues`.
- **F-KA-22** `focus-unclear`. Right after first run with one request in the list, `j` did nothing (`0/1`). It needed `backtab` first, and nothing showed which pane had focus.
- **F-KA-23** `no-keyboard-path`. The tour card `[ Don't show again ]` has no key; any key, `Tab` included, dismisses the card. The live tip names a palette route.

### 4. Regressions vs `ux-loop/iter-01/parts/nav-report-keyboard.A.md`

Worse:
- traffic-chip-filters: the palette's first match for `4xx` now runs Ritual's filter and leaves Traffic (F-KA-04), so the Proxy filter needs an extra `down`.
- No other surface got worse in reach or action count.

Better:
- traffic-header-menu: no → yes, 1 action (`shift+f6`, named in the row menu).
- traffic-all-list: 3 → 2 (`alt+v enter`); the sockets view is in the same menu.
- lens-default-note: no → yes (`--no-example`).
- tutorial-last: no → yes, through the palette's `Tutorial: skip this chapter` (26 actions).
- live-tip: no → yes (selection in an editor under Live tips).
- context-menu-convert-sub: partial → yes (Recast editor).
- traffic-row-menu, traffic-exchange-open, traffic-delete-confirm, traffic-comment-edit, context-menu-editor, pivot menus: one action fewer each, because row 20 is selected at start with a visible `▸`.
- toast 4 → 3, copy-as 3 → 2, recipe-apply 12 → 11, scry-identical 9 → 8, scry 5 → 4, crumb menu 6 → 3, logger-clear 6 → 5, logger-paused 4 → 3.
- Discovery: Go, Space, Mode and Settings section letters are now bold and underlined, so `space g` and `space y` are visible rather than guessed. The status line now advertises `M-; menu` and `. pivot`, and help is searchable.
- Quit and Switch dialogs now name the real proxy (`127.0.0.1:8080`) rather than random ports.


---

## Group B

## Navigation report: keyboard, group B (session kbB2), iter-02

Sections: Map lens, Findings lens, Signals lens, Jobs lens, Dashboard, Extensions and plugin tabs.
Default start 120x40 (`--example`) unless noted. "Way back" = to the Traffic list as shown after start.
Totals (82 ids): **yes 55 · partial 1 · no 1 · n/a 25**.

Discovery key: **hint** = visible on screen (status line, empty state, menu row, highlighted menu letter), **help** = `?` overlay,
**palette** = found by searching `Ctrl+P`, **guess** = guessed, **trial** = trial and error.
Universal way back: `Esc` (once per open overlay) then `Ctrl+G` `t` (2 actions). It worked from every surface reached.
Action counts are from a fresh launch; `text:…` counts as 1 action.

### 1. Summary table

| id | reached | actions | discovery | way back | 80x24 ok |
|---|---|---|---|---|---|
| map-lens | yes | 2 | hint (`^G go to`, Go to menu letter `M` underlined) | yes, 2 | yes |
| map-surface-tree | yes | 2 | hint | yes, 2 | yes (stray `▀` column with peek, F-KB-18) |
| map-surface-empty | yes (filter-empty) | 4 | hint (`/ filter…` in context line) | yes, 3 (`x`, Ctrl+G t) | not rechecked |
| map-card-host | yes | 2 | hint (card shown on arrival) | yes, 2 | yes (via peek) |
| map-card-service | yes | 3 | trial | yes, 2 | yes (peek) |
| map-card-path | yes | 9 | trial | yes, 2 | yes (peek, Enter opens full card) |
| map-card-param | yes | 13 | trial (Tab into card, ↓↓, Enter) | yes, 3 (Esc, Ctrl+G t) | yes (header cramped, F-KB-20) |
| map-peek | yes (80x24) | 4 | hint (`v close peek` after; help `v Peek the Map card`) | yes, 3 | n/a (only <100) |
| map-urls | yes | 8 | trial (node menu row `Show discovered URLs`) | yes, 3 | yes |
| map-node-menu | yes | 4 | palette/help (`Shift+F10`); no status-line hint | yes, 3 | yes (`▾ 4 more`) |
| map-run-submenu | yes | 11 | trial (node menu `Run ▸`, →) | yes, 4 | not rechecked |
| map-run-confirm | n/a | – | no tool installed | – | – |
| map-run-info | yes | 12 | trial (Enter on `not installed` row) | yes, 4 | not rechecked |
| map-wordlist-picker | n/a | – | ffuf not installed | – | – |
| map-edit-command | n/a | – | no tool installed | – | – |
| map-scan-nmap | yes | 3 | help (`n Scan with nmap…`); Space menu row has no letter | yes, 3 | yes |
| map-rescan-menu | n/a | – | no host scanned (nmap missing) | – | – |
| map-run-on-shown | n/a | – | needs installed tool | – | – |
| map-origins-dialog | n/a | – | example has a single origin | – | – |
| map-import-scan | yes | 3 | palette (`Import scan… i`) / help | yes, 3 | yes |
| map-also-scope | n/a | – | needs installed tool | – | – |
| map-out-of-scope-confirm | n/a | – | needs installed tool | – | – |
| map-cred-picker | n/a | – | needs nxc + stored credential | – | – |
| map-session-ffuf | n/a | – | ffuf not installed | – | – |
| map-scope | yes | 5 | palette/help (`Open view menu Alt+V`), then view menu row | yes, 2 | yes (Include heading missing, F-KB-03) |
| map-scope-rule-form | yes | 6 | hint (`a include`) | yes, 3 | yes |
| map-scope-import | yes | 3 | palette (`Target: Import scope rules`, no key) | yes, 3 | yes |
| map-scope-remove-confirm | yes | 6 | hint (`Del remove`) | yes, 3 | yes |
| map-scope-start-confirm | yes | 10 | trial (remove all rules, back to surface, `a`) | yes, 3 | not rechecked |
| map-creds | yes | 6 | palette/help (Alt+V), view menu row | yes, 2 | yes |
| map-cred-form | n/a | – | keychain unavailable (no D-Bus); `a` and palette `Add credential…` now refuse with an explanation instead of opening the form | – | – |
| map-cred-delete | n/a | – | keychain unavailable, no credential can exist | – | – |
| findings-lens | yes | 2 | hint (Go to menu letter `F`) | yes, 2 | yes |
| findings-list | yes | 3 | hint (empty state `n starts a blank one`) | yes, 2 | yes |
| findings-detail | yes | 3 | hint | yes, 2 | yes (choices cut, F-KB-19) |
| findings-viewer | yes | 5 | trial (Enter on Evidence row; status `Enter open`) | yes, 2 | yes |
| findings-cvss-edit | yes | 7 | hint (`Enter sets one`) | yes, 3 | not rechecked |
| findings-status-menu | yes | 6 | hint (`Enter menu`) | yes, 3 | not rechecked |
| findings-duplicates-menu | partial | 9 | hint (`m merge` on a Notice row) | yes, 3 | – |
| findings-list-menu | yes | 6 | palette/help (Shift+F10) | yes, 3 | not rechecked |
| findings-header-menu | yes | 6 | hint (list menu row `Columns and sort… Shift+F6`) | yes, 3 | yes |
| findings-export | yes | 9 | trial (list menu row) | yes, 3 | not rechecked |
| findings-import | yes | 8 | trial (list menu row) | yes, 3 | not rechecked |
| findings-merge-confirm | yes | 5 | hint (`m merge`) | yes, 3 | not rechecked |
| findings-delete-confirm | yes | 6 | palette/menu (`Delete finding… Del`) | yes, 3 | not rechecked |
| findings-evidence-remove | yes | 7 | hint (`Del remove` on Evidence row) | yes, 3 | not rechecked |
| signals-lens | yes | 2 | hint (Go to letter `S`) | yes, 2 | yes |
| oracle-off | yes | 2 | hint | yes, 2 | yes |
| oracle-consent | n/a | – | turning Oracle on needs Settings + restart and a server | – | – |
| oracle-new-client-confirm | n/a | – | Oracle not running | – | – |
| oracle-interactions | n/a | – | Oracle not running | – | – |
| oracle-interaction-detail | n/a | – | Oracle not running | – | – |
| oracle-payloads-field | n/a | – | Oracle not running | – | – |
| oracle-row-menu | n/a | – | Oracle not running | – | – |
| canary-workbench | yes | 5 (or 1 with `Alt+Shift+M`) | palette/help (Alt+V), view menu row | yes, 2 | yes |
| canary-new | yes | 6 | hint (`n makes one`, `n new`) | yes, 3 | yes |
| canary-rename | yes | 8 | menu row (`Rename canary F2`); not in status hints | yes, 3 | not rechecked |
| canary-delete | yes | 8 | menu row (`Del`) | yes, 3 | not rechecked |
| canary-hit-detail | yes | ~33 | trial (type token into Recast request, cast, `Alt+Shift+M`, Tab Tab ↓) | yes, 2 | not rechecked |
| canary-menu | yes | 8 | palette/help (Shift+F10) | yes, 3 | not rechecked |
| jobs-lens | yes | 2 | hint (Go to letter `J`) | yes, 2 | yes |
| jobs-tools | yes | 2 | hint | yes, 2 | yes |
| jobs-results | n/a | – | no finished job (no tool installed) | – | – |
| jobs-run-form | yes (non-example project) | 6 (`start --no-example`, Enter, Esc lens note, Ctrl+G, j, n) | hint (empty state says `In your own project n runs one`) | yes, 3 | not rechecked |
| jobs-run-confirm | n/a | – | no tool installed | – | – |
| jobs-cancel-confirm | n/a | – | no job can run | – | – |
| browser-confirm | n/a | – | `HEXE's browser cannot start` | – | – |
| browser-strip | n/a | – | browser cannot start | – | – |
| browser-refused-hosts | n/a | – | browser not open | – | – |
| browser-reset-confirm | yes | 6 | palette | yes, 3 | not rechecked |
| scans-tasks | yes | 5 (or 1 with `Alt+Shift+S`) | palette/help (Alt+V), view menu row | yes, 2 | yes |
| scans-issue-detail | yes | ~26 | trial (run a reflecting check, `Alt+Shift+S`, Tab, ↓) | yes, 2 | yes |
| scans-task-menu | yes | ~25 | palette/help (Shift+F10) | yes, 3 | not rechecked |
| scans-rerun-form | yes | ~25 | menu row (`Shift+R`) | yes, 3 | yes |
| scans-cancel-confirm | n/a | – | loopback scans finish in under a second | – | – |
| dashboard | yes | 2 | palette (`Go to Dashboard (tool 1) · l in Space menu`) | yes, 2 | yes |
| extensions | yes | 2 | hint (Go to letter `x` underlined) | yes, 2 | yes |
| extensions-row-menu | yes | 4 | palette/help (Shift+F10) | yes, 3 | not rechecked |
| extensions-operations | yes | 3 | hint (`l loads plugins`; `ops` row in Details) | yes, 2 | yes |
| plugin-tab | yes | 13 | trial (Go to menu › Plugins › `◇ Hosts seen`, no letter) | yes, 2 | yes |
| plugin-actions-menu | yes | 14 | palette/help (Shift+F10) | yes, 3 | not rechecked |
| plugin-row-menu | no | 3 strategies | demo view stays `0 rows`; proxied curl returned 403 and added no row | – | – |

### 2. Path per surface (from `harness log`)

Map (fresh `start --cols 120 --rows 40`):
- map-lens / tree / card-host: `key ctrl+g` · `key m`. The Go to menu letters are now underlined, so `m` was visible.
- map-card-service: + `key down`. map-card-path: + `key down`×7 (on `export GET ?fmt ?from`).
- map-card-param: … · `key tab` · `key down down` · `key enter`. Esc goes back to the path card.
- map-node-menu: on a tree row `key shift+f10` (the Map status line shows no menu key).
- map-run-submenu / run-info: on `9001 http`: `key shift+f10` · `key down`×6 · `key right` · `key enter`. The submenu now lists only `ffuf: common paths` and `ffuf: raft-small directories`.
- map-urls: on the service `key shift+f10` · `key end up up` · `key enter`.
- map-surface-empty: `key /` · `key 'text:zzzz'` → `1 host hidden by the filter / edit · x clear filters` appears while typing.
- map-scan-nmap: `key n` (from help, section "Services"); map-import-scan: palette `text:import scan` showed `i`, then `key i`.
- map-scope: first tried the `▾` chip with Tab/→ (no effect, same as iter-01). Palette `text:view menu` → `Navigation: Open view menu Alt+V`. Then `key alt+v` · `key down` · `key enter`. Help also lists it (`Global · Navigation · Open view menu Alt+V`).
- map-scope-rule-form `key a`; remove-confirm `key del`; scope-import: `i` and Tab did nothing; the Space menu (Alt+;) has no row for it; palette `text:import scope` · `key enter`.
- map-scope-start-confirm: `key del` `key y` · `key alt+v enter` · `key a`.
- map-creds: `key alt+v down down enter`. `a` → status toast `! Can't add a credential: no D-Bus session bus`; palette `Add credential… a` does the same.
- map-peek (80x24): `key ctrl+g m down v`.

Findings: `key ctrl+g f` (empty state) · `key n` (detail, title in edit) · `key 'text:XSS' enter` · `key down` · `key enter` (status menu) · `key esc down down enter` (CVSS pickers, no value set) · `key esc shift+tab shift+f10` (list menu) · `key esc shift+f6` (header menu) · `key esc shift+f10 end up enter` (export) · `key esc shift+f10 end enter` (import) · `key esc del` (`Delete F-1?`). Evidence: from Traffic `key alt+f alt+f alt+F` · `key tab` · `key m` (`Merge evidence into F-2?`). Third finding: `key esc ctrl+g t alt+f alt+F m` → still `Merge … into F-2?`; `key shift+f10` in detail offers only `Merge evidence into F-2… m`; `key esc home down m` → `Merge evidence into F-1?`. Viewer: `key esc end enter`. Evidence remove: `key shift+tab del`.

Signals: `key ctrl+g s` (Oracle off; text explains Settings + restart). Canary: `key alt+v down enter` · `key n` · `key 'text:tok1' enter` · `key f2` (rename line) · `key esc del` (delete) · `key esc shift+f10` (menu). Hit: `key esc ctrl+g t ctrl+r alt+R` · `key home right×14 'text:cnry_…'` · `key ctrl+space` · `key alt+M` · `key tab tab down`.

Jobs: `key ctrl+g j` (empty state explains tools are unavailable in the example). Run form: `start --no-example` · `key enter` (Temporary project) · `key esc` (lens default note) · `key ctrl+g j` · `key n`. Scans: `key alt+v down enter`. Scan: `key ctrl+g t ctrl+r alt+R f9` · `key tab enter` · `key down×8 right` · `key end up up up enter` (Reflected input: unencoded syntax…) · `key esc` (still in INSERTION) · `key alt+S` · `key shift+f10` (task menu) · `key esc R` (rerun form) · `key esc tab down` (issue detail). Browser: palette `text:browser` · `key down down down enter` (reset confirm); `Open HEXE's browser…` → `! HEXE's browser cannot start`.

Dashboard: Go to menu has no Dashboard row. Palette `dashboard` showed `l in Space menu`. `key space` · `key l`.

Extensions: `key ctrl+g x` · `key l` (3 plugins) · `key shift+f10` (row menu). Plugin tab: `key ctrl+g` · `key right` · `key down`×6 · `key enter` (`◇ Hosts seen`) · `key shift+f10` (actions menu, rows disabled `select a host`). Row menu: `curl -x <proxy> http://127.0.0.1:<demo>/` → 403, still `0 hosts, 0 requests`.

80x24 pass: replayed Map (tree, peek, node menu, URLs, scope, rule form, remove confirm, creds, scope import, nmap, import scan, path card, param card), Findings (list, detail, viewer, header menu), Signals (oracle off, canary new), Jobs (tools, scans, a scan run, rerun form, issue detail), Dashboard (Space `l`), Extensions (load), plugin tab. All reachable with the same keys.

### 3. Friction log

**F-KB-01** `hidden-affordance`: the new view menu (`Alt+V`) is not hinted where it is first needed. The Map surface status line lists `a include · e exclude · r run` but not `M-V views`; it appears only in other views (Credentials, Canaries, Scan tasks). `▾` cannot be reached with Tab/→. Found via palette.
```
 0 | Map ▾ surface  scope 1  creds   / filter…   in scope  1 │ 127.0.0.1
39 | 127.0.0.1 │ Intercept off    Enter open · ^G go to · F8 mode · a include · e exclude · r run · ^P palette · Space menu
```

**F-KB-02** `hidden-affordance`: in the Space menu the context section rows have no highlighted letter (`scan with nmap…`, `import scan…`, and `views…`, `modes…`, `variables…`, `hooks…`); the Go to menu row `◇ Hosts seen` has no letter either (→ then ↓×6).
```
36 |                                                                             Map
37 |                                                                             scan with nmap…
38 |                                                                             import scan…
```

**F-KB-03** `layout-break`: the Scope view's first render has no `Include (1)` heading (blank row, then the rule); it appears once a dialog opens. Seen at 120x40 and 80x24.
```
 2 | + Include  + Exclude  Edit  Remove  Import…  Export…
 3 |
 4 | ▸ [x] http 127.0.0.1 port 9003
 6 | Exclude (0)
```

**F-KB-04** `dead-end`: after removing the only scope rule (`0 rules`), the Map context line still says `in scope 1` and the host card `host · in scope`.
```
 0 | Map ▾ surface  scope  creds   / filter…     in scope  1 │ 127.0.0.1                                    host · in scope
```

**F-KB-05** `dead-end`: the Scope view with 0 rules is empty below the button row, no hint (unchanged).

**F-KB-06** `focus-unclear`: the Findings status menu opens at rows 10–16 on the list/detail border, seven rows below the Status row it belongs to.
```
 3 | … │ Status      [Draft] Confirmed  False positive  Fixed
10 |                                                 ┏━━━━━━━━━━━━━━━━━━━┓    empty · Enter writes it
11 |                                                 ┃▸ ✓ Draft          ┃ion empty · Enter writes it
```

**F-KB-07** `focus-unclear`: a new finding's Title is in edit mode with the placeholder not selected, so typing appends (`New findingXSS`, unchanged).

**F-KB-08** `focus-unclear`: `Alt+Shift+F` after creating a finding landed with the list focused the first time and the Detail focused the second time, so the next key goes to different panes.

**F-KB-09** `hidden-affordance`: with two `Possible duplicate` notices there is no duplicates list; `m` and the detail menu (`Merge evidence into F-2… m`) only offer the first. F-1 is reachable only by moving to the second Notice row and pressing `m`.
```
 2 | … │ Notice      Possible duplicate of F-2 (similar title, 100…
 3 | … │ Notice      Possible duplicate of F-1 (similar title, 100…
```

**F-KB-10** `hidden-affordance`: the Findings list menu starts with `No pivots here` followed by seven empty rows before the first action.
```
 8 |   ┃  No pivots here                                   ┃
 9 |   ┃                                                   ┃
…
16 |   ┃▸ New finding                                    n ┃
```

**F-KB-11** `hidden-affordance`: canary new/rename is still a bare bottom line with no Enter/Esc hint; the status line is empty of hints while it is open. `F2` rename is not in the Canaries status hints (only in the menu).
```
38 | New canary label: _
39 | Canaries │ Intercept off │ ◆ example
```

**F-KB-12** `focus-unclear` (colour-only): canary rows, Hits rows and scan Issues rows show the selected row only by a grey background (`bg=#444444`), no `▸`.

**F-KB-13** `inconsistent-binding`: the Scan tasks context menu is titled `request #21` and starts with `→ Send to Comparer` / `Related` pivots, though the selected thing is task #1.
```
 5 | ┏ request #21 ━━━━━━━━━━━━━━━━━━━━━━━━━━┓
 7 | ┃▸ → Send to Comparer                   ┃
14 | ┃  Open scan detail               Enter ┃
```

**F-KB-14** `focus-unclear`: after picking a check in the insertion dropdown (Enter starts it), the app stays in INSERTION mode; the scan runs but the next keys still drive insertion points until Esc.
```
39 | INSERTION  2/9 param.value                                     Tab next · Enter checks · s repeat · m mark · Esc leave
```

**F-KB-15** `dead-end`: toasts outlive their event and hide status hints: `Scanning… · Alt+Shift+S watches results` stays after the scan is done; `! Can't add a credential…` follows into Traffic; `Recording the example session…` replaces the Map/Findings hints on arrival.

**F-KB-16** `inconsistent-binding`: Dashboard has a lens chip (`Dashboard ▾`) like the other lenses but no row in the Go to menu; it is reachable only as `event log` (`Space` `l`) or from the palette.

**F-KB-17** `inconsistent-binding`: help still uses classic names (`Here: global > target > services > sitemap > list > map_tree`, sections `Site map`, `Services`); the palette shows `Settings: Settings: Browser`.

**F-KB-18** `layout-break`: at 80x24 with the peek open, a stray `▀` column sits at the right edge of the Map tree (unchanged).
```
 2 | ● ▼ 127.0.0.1                                                 20 ▄▄▄▄▄▄       ▀
```

**F-KB-19** `layout-break`: at 80x24 the finding detail cuts Status/Severity choices with no ellipsis (`[Draft] Confirmed`, `None [Info] Low  Medium`); at 120x40 the browser reset dialog cuts `…for this project are de…` (both unchanged).

**F-KB-20** `layout-break`: at 80x24 the param card rule has no gap before the line (`‹ GET /api/v1/export › from────`), and the context line shows a stray dash `creds –` while a card is open.

**F-KB-21** `dead-end`: the plugin `Hosts seen` view stays `0 rows` in the example project; a request through the proxy returned 403 and added nothing, so the plugin row menu can't be reached.

**F-KB-22** `focus-unclear` (colour-only): disabled menu rows are told apart by grey text only; `Edit` in the node menu is bold grey and looks almost like an enabled row.

### 4. Regressions (compared with `ux-loop/iter-01/parts/nav-report-keyboard.B.md`)

Worse:
- map-cred-form: yes (5) → n/a. Without a keychain the form no longer opens; the view and a toast explain why. This is a loss of reach but removes the old dead end.
- map-node-menu: 3 → 4 actions (same path; counted from the host row then a service row). No real change.
- canary-hit-detail: ~22 → ~33 actions, because this run counted each cursor move; the path is the same.
- New friction not seen in iter-01: Scope view missing `Include (1)` heading on first render (F-KB-03), stale `in scope 1` after the last rule is removed (F-KB-04), status menu placed away from its row (F-KB-06), task menu titled `request #N` (F-KB-13), INSERTION mode staying on after a scan starts (F-KB-14), empty block in the Findings list menu (F-KB-10).

Better:
- findings-header-menu: no → yes (list menu row `Columns and sort… Shift+F6`).
- findings-duplicates / merge: `m` now opens `Merge evidence into F-N?` instead of `Delete F-N now?`; the right duplicate is chosen by the Notice row (was partial with a misleading dialog, now partial but correct).
- Go to menu: every lens/tool row shows an underlined letter (F-KB-01 iter-01 fixed); `x` Extensions and `e` Settings no longer guessed.
- Space menu: most rows now show an underlined letter (`n` include, `w` in Traffic, `l` event log, …); context rows still don't (F-KB-02).
- View switching: `Alt+V` view menu exists (palette, help, some status lines); scope/creds/canary/scans no longer need a palette search by name (iter-01 F-KB-03 fixed).
- Map filter: `1 host hidden by the filter / edit · x clear filters` shows while typing (iter-01 F-KB-09 fixed).
- CVSS: Enter on the CVSS row opens the pickers without setting a score (iter-01 F-KB-14 fixed).
- Map card focus: after Tab the tree's `▸` turns grey and the card's `▸` is bold accent (iter-01 F-KB-05 improved).
- Credentials: `+ Add stays off until a keychain answers` is stated before any typing (iter-01 F-KB-10 fixed).
- Export dialog: the focused field label is bold accent (iter-01 F-KB-13 improved for Export).
- Traffic starts with row 20 selected, so `Ctrl+R` works without moving first (iter-01 F-KB-28 fixed).
- Node menu title is now the node (`127.0.0.1:9001`), not `Pivot · …` (iter-01 F-KB-04 partly fixed; still no status hint).


---

## Group C

## Navigation report · keyboard-only · group C · iter-02

Session `kbC2`, keyboard only (no mouse events). Sections: Apprentice, Recast, Ritual, Insertion points and Quick Cast, Transmuter, Comparer.
Start view = Traffic list right after `harness start` (120x40). New in this build: row 20 is preselected at start, so "send this row" paths are shorter.
"Way back" = Traffic list via `ctrl+g t` (2 actions) unless noted; it worked from every surface once overlays were closed with `esc`.
Raw log: `ux-loop/harness/run/kbC2.log`.
Environment note: other testers run in parallel; proxy port 8080 and Apprentice port 8072 were held by other sessions (`msC2`), which made Tier 2 fail to bind (`Cannot bind 127.0.0.1:8072`). That's the shared machine, not the app.

### 1. Summary table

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

### 2. Path per surface (from the harness log, grouped)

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

### 3. Friction log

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

### 4. Regressions (vs `ux-loop/iter-01/parts/nav-report-keyboard.C.md`)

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
