# Navigation report: keyboard only, group A (session kbA2), iteration 2

Tester: keyboard only. Sections: Global chrome, First run / startup, Global overlays and menus,
Traffic lens, Held lens, Message views, Settings, Tutorial and tips.
Default start is 120x40 (`start`, onboarding seeded, example project). The action count is the number of keys sent
after a fresh launch; a `text:...` typing counts as 1. "Way back" means back to the Traffic list as it is right after
start. External requests (curl through the proxy) are marked `+curl` and are not counted.
Help (`?`) is now searchable: typing filters the keys. I used it instead of paging.

## 1. Summary table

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

## 2. Path per surface (harness syntax; each from `harness --session kbA2 start` unless noted)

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

## 3. Friction log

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

## 4. Regressions vs `ux-loop/iter-01/parts/nav-report-keyboard.A.md`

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
