# Navigation report: keyboard only, group A (session kbA)

Tester: keyboard-only, iteration 1. Sections: Global chrome, First run / startup, Global overlays and menus,
Traffic lens, Held lens, Message views, Settings, Tutorial and tips.
Default start 120x40 (`start`, seeded onboarding, example project). Action count = keys sent after the fresh
launch (a `text:...` typing counts as 1). "Way back" = back to the Traffic list as shown right after start.
Discovery was mostly the help overlay (`?`), which I paged through once at the start to learn the keymap.

## 1. Summary table

| id | reached | actions | discovery | way back (actions) | 80x24 ok |
|---|---|---|---|---|---|
| context-line | yes | 0 | visible | yes, 0 | yes (chips `2xx 3xx 4xx 5xx static scope` only show at 80, not at 120) |
| status-line | yes | 0 | visible | yes, 0 | yes |
| rail | partial | 0 (start at 160 cols) | visible | yes, 0 | n/a (≥150 only). Never got keyboard focus: `Tab`/`Shift+Tab` skip it |
| rail-bench | yes | 0 (160 cols) | visible | yes, 0 | n/a |
| toast | yes | 4 (`j space y enter`) | visible hint | yes, 0 (toast stays in the status line) | yes |
| too-small | yes | 1 (`resize 50 14`) | n/a (window action) | yes, resize | n/a |
| lens-default-note | no | – | – | – | – (not shown on `--first-run --no-example`; precondition can't be produced from a fresh config) |
| startup-open-project | yes | 0 (`--first-run --no-example`) | visible | yes, Enter → main view | yes |
| walkthrough-authorized | yes | 1 (`enter`) | visible | yes | yes |
| terminal-choice | yes | 2 | visible | yes | yes (shows `(best guess)`, not `(detected)`) |
| colours-choice | yes | 3 | visible | yes | yes |
| tutorial-question | yes | 4 | visible | yes | yes |
| walkthrough-certificate | yes | 6 (`down enter` = Live tips) | visible | yes | yes |
| walkthrough-proxy | yes | 7 | visible | yes | yes |
| walkthrough-check | yes | 8 | visible | yes, Enter (9) | yes (`seen` state shown after a request through the proxy) |
| command-palette | yes | 1 (`ctrl+p`) | status hint `^P palette` | yes, Esc (1) | yes |
| help-overlay | yes | 1 (`?`) | status hint | yes, Esc | yes |
| go-menu | yes | 1 (`ctrl+g`) | status hint `^G go to` | yes, Esc | yes |
| mode-menu | yes | 1 (`f8`) | status hint `F8 mode` | yes, Esc | yes |
| space-menu | yes | 1 (`space`) | status hint `Space menu` | yes, Esc | yes |
| space-menu-act-marked | yes | 4 (`f8 m space alt+;`) | help screen | yes, Esc Esc | yes |
| go-to-id-prompt | yes | 2 (`space g`) | trial-and-error (letter not visible) | yes, Esc / Enter | yes |
| quit-dialog | yes | 1 (`ctrl+q`) | status hint | yes, Esc | yes |
| context-menu-editor | yes | 3 (`j tab shift+f10`) | help screen | yes, Esc | yes (scrolls, `▾ 7 more`) |
| context-menu-convert-sub | partial | 19 (Held: `ctrl+g h ctrl+t` + request + `shift+end shift+f10` + 13×`down` `right`) | help screen | yes | not retried |
| pivot-menu-section | yes | 2 (`j .`) | help screen | yes, Esc | yes |
| pivot-popup | yes | 2 (`j .`) | help screen | yes, Esc | yes |
| copy-as-menu | yes | 3 (`j space y`) | Space menu row (letter hidden) / help | yes, Esc | not retried |
| recipe-apply-menu | yes | 12 (`j tab shift+end shift+f10` 6×`down` `right down enter`) | trial-and-error | yes, Esc | yes |
| recipe-preview | yes | 13 (+`enter`) | trial-and-error | yes, Esc | yes |
| pipe-to-shell-prompt | yes | 4 (`j enter alt+; v`) | Space menu row | yes, Esc Esc | yes |
| variables-view | yes | 3 (`ctrl+p text:variables enter`) | palette | yes, Esc | yes |
| set-variable-prompt | yes | 6 (`j tab shift+end ctrl+p text enter`) | palette | yes, Esc Esc | yes |
| hooks-menu | yes | 3 (`ctrl+p text:hook enter`) | palette | yes, Esc | yes |
| entity-tags-dialog | yes | 5 (`ctrl+g m ctrl+p text:add a tag enter`) | palette | yes, Esc `ctrl+g t` (3) | yes |
| entity-note-dialog | yes | 5 (`ctrl+g m ctrl+p text:edit the note enter`) | palette | yes, Esc `ctrl+g t` | yes |
| scry-side-by-side | yes | 5 (`j shift+f12 j j ctrl+f12`) | help screen | yes, Esc | partial: opens Unified at 80; fails in Traffic › all |
| scry-unified | yes | 6 (+`u`) | in-overlay hint line | yes, Esc | yes |
| scry-identical | yes | 9 (`space g text:10 enter shift+f12 space g text:18 enter ctrl+f12`) | trial-and-error | yes, Esc | not retried |
| project-picker-open | yes | 3 (`ctrl+p text:open project enter`) | palette | yes, Esc | yes |
| project-picker-new | yes | 3 (`ctrl+p text:new project enter`) | palette | yes, Esc | yes |
| project-save-as | partial | 5 in a temporary project (`enter`, `ctrl+p text:save project as enter`) | palette | yes, Esc | not retried. Palette `save project` ranks other rows first; got a `Save project as` picker, not a `Save project as?` modal; refused in the example project |
| project-switch-confirm | yes | 5 (`ctrl+p text:new project enter text:proj1 enter`) | palette | yes, Esc | yes |
| close-example-confirm | yes | 2 (`ctrl+g y`) | visible letter in Go menu | yes, Esc | yes |
| traffic-lens | yes | 0 | visible | – | yes |
| traffic-proxy-list | yes | 0 | visible | – | yes |
| traffic-all-list | yes | 3 (`ctrl+p text:go to logger enter`) | trial-and-error | yes, `ctrl+g t` | yes (the `from proxy recast ritual` chips only show at 80) |
| traffic-sockets-list | partial | 1 (`alt+shift+w`) | help screen | yes, `ctrl+g t` (2) | yes. Empty: no WebSocket traffic, so no `▸ WebSockets history · N` header |
| traffic-socket-message | n/a | – | – | – | – (no WebSocket rows in the example) |
| traffic-filter-field | yes | 1 (`/`) | status hint | yes, Esc | yes |
| traffic-chip-filters | partial | 3 (`ctrl+p text:history filter: 4xx enter`) | palette | yes, `x` | chips only visible at 80. At 120 no chip text and no sign that a filter is on |
| traffic-body-search | yes | 2 (`space ;`) | Space menu row | yes, Esc | yes |
| traffic-peek | yes (80x24) | 2 (`j v`) | status hint `v peek` | yes, `v` | yes |
| traffic-exchange-preview | yes | 1 (`j`) | guessed | yes, 0 | n/a (<100 uses peek) |
| traffic-exchange-open | yes | 2 (`j enter`) | status hint `Enter open` | yes, Esc (1) | yes |
| traffic-row-menu | yes | 2 (`j shift+f10` or `j .`) | help screen | yes, Esc | yes |
| traffic-header-menu | no | – | – | – | no keyboard path found (`shift+f10` on header, palette "header"/"column" tried) |
| traffic-crumb-menu | yes | 6 (`ctrl+p text:go to logger enter`, `ctrl+p text:folded columns enter`) | palette (trial-and-error) | yes, Esc | yes |
| traffic-delete-confirm | yes | 2 (`j del`) | help screen | yes, Esc | yes |
| traffic-comment-edit | yes | 2 (`j c`) | help screen | yes, Esc/Enter | yes |
| traffic-mark-rows | yes | 2 (`f8 m`) | visible menu | yes, Esc | yes |
| logger-clear-confirm | yes | 6 (`ctrl+p text:go to logger enter ctrl+p text:clear the log enter`) | palette | yes, Esc | not retried |
| logger-paused | yes | 4 (`… enter p`) | help screen | yes, `p` | yes |
| held-lens | yes | 2 (`ctrl+g h`) | Go menu row | yes, `ctrl+g t` | yes |
| held-off | yes | 2 | visible | yes | yes |
| held-waiting | yes | 3 (`ctrl+t`) | in-view hint | yes | not retried |
| held-request | yes | 3 + an outside request (curl through the proxy) | in-view hint | yes, `ctrl+f` | not retried |
| held-response | yes | +`ctrl+p text:intercepting responses enter ctrl+f` (≈7) | palette | yes, `ctrl+f` | not retried |
| held-ws-message | n/a | – | – | – | – (no WebSocket source) |
| held-editor-menu | yes | 4 (`… shift+f10`) | help screen | yes, Esc | not retried |
| held-leave-confirm | no | – | – | – | `ctrl+g t` with 1 pending left without any prompt, and the request stayed pending |
| message-editor | yes | 2 (`j enter`) | status hint | yes, Esc | yes. Status shows only `1:1`, not `Ln N, Col N · N/N B` |
| message-brief | yes | 5 (`j enter ctrl+p text:view: brief enter`) | palette | yes | yes (peek uses brief) |
| message-raw | yes | 2 (default) | visible | yes | yes |
| message-hex | yes | 5 (`… text:view: hex`) | palette | yes | not retried |
| message-render | yes | 4 (`j enter tab alt+r`) | help screen | yes, `alt+r` | not retried |
| render-states | no | – | – | – | `F6` only cycles the available renderers (HTML text / source / decoded body), so no unavailable-engine state appears |
| message-truncated | n/a | – | – | – | – (no big body in the example) |
| settings | yes | 2 (`ctrl+g e`) | Go menu row | yes, `ctrl+g t` | yes (`Project`/`Files` rows fall off the bottom) |
| settings-section | yes | 3 (`ctrl+g e m`) | help screen | yes | yes |
| settings-readonly-sections | yes | 2 | visible | yes | partial (list cut at 80x24) |
| settings-problems | n/a | – | – | – | – (no config problems in a fresh config) |
| settings-keymap | yes | 3 (`ctrl+g e y`) | help screen | yes | layout-break in the status line at both sizes |
| settings-wordlists | yes | 3 (`ctrl+g e w`) | help screen | yes | not retried |
| settings-apprentice | yes | 3 (`ctrl+g e a`) | help screen | yes | not retried |
| settings-guard | yes | 5 (`ctrl+g e down down space`) | visible `asks` | yes, Esc | not retried |
| settings-api-key-remove | no | – | – | – | needs a stored key (endpoint + keychain + typing); not tried |
| settings-secret | partial | 6 (`ctrl+g e l down down v`) | visible `v show` | yes | not retried. Token unset, so nothing to reveal |
| tutorial-forget-confirm | yes | 5 (`ctrl+g e h end enter`) | visible button | yes, Esc | yes |
| tutorial-map | yes | 4 (`ctrl+g k esc ctrl+g k`) | toast `Ctrl+G k continues` | yes, Esc | yes |
| tutorial-callout | yes | 2 (`ctrl+g k`) | visible Go menu letter | yes, Esc | yes |
| tutorial-strip | yes (80x24) | 2 (`ctrl+g k`) | – | yes, Esc | yes; also appears at 120 under the help overlay |
| tutorial-not-yet | yes | 5 (`ctrl+g k enter enter enter`) | – | yes | not retried |
| tutorial-last | no | – | – | – | no key for `[ Skip ]`/`[ Back ]`/`[ Show me ]`; finishing 8 chapters would take more than 40 actions |
| practice-tasks | yes | 2 (`ctrl+g b`) | visible letter in Go menu | yes, Esc | yes |
| first-visit-tour | yes | first-run setup (10) + `ctrl+g u` | – | yes, any key | not retried |
| live-tip | no | – | – | – | tips mode; Held, Map, Recast selection, many tools visited, no `Tip` shown |
| example-restart-confirm | no | – | – | – | palette `Open example project` → `This is the example project`; tutorial `Start over` not reachable by key |

Counts (98 ids): yes 80, partial 6, no 8, n/a 4.

## 2. Path per surface (harness syntax; each starts from `harness --session kbA start` unless noted)

- Global chrome: `start --cols 160 --rows 40` shows the rail and bench. Toast: `key j space y` + `key enter` → `Copied URL · via terminal (OSC 52)`. too-small: `resize 50 14`.
- First run: `start --first-run --no-example`, then `key enter` (temporary project) → walkthrough 1, `enter` → terminal, `enter` → colours, `enter` → Welcome, `down enter` → walkthrough 2, `enter` → 3, `enter` → 4, `enter` → main view.
- Overlays: `key ctrl+p`; `key ?`; `key ctrl+g`; `key f8`; `key space`; `key f8 m` / `key j space j space` / `key alt+;` (act on 2 marked); `key space g` + `'text:13' enter`; `key ctrl+q`.
- Editor context and convert: `key j tab shift+f10`. Convert only works in an editable editor: in Traffic it says `Convert selection read-only`. In Held (after `ctrl+g h ctrl+t` and a request through the proxy): `key shift+end shift+f10`, 13×`down`, `right`.
- Recipe: `key j tab shift+end shift+f10`, 6×`down`, `key right` (Selection ▸), `key down enter` (Transmute with recipe…), `key enter` (preview). First tried the Space menu `x transmute…`; it did not show the recipe list.
- Pipe: `key j space v` → `pipe to shell… · open the message first`; then `key esc enter`, `key space v` → toast `Read-only message` (Space does not open the menu inside the editor); `key alt+;` `v` works.
- Variables / hooks / tags / note / projects: all through the palette, as in the table. Tags and note from a Traffic row → `Can't tag this · not a host, service, endpoint or param`; worked after `ctrl+g m`.
- Scry: `key j shift+f12`, `key j j ctrl+f12`, `key u`. Identical: go-to-id 10, `shift+f12`, go-to-id 18, `ctrl+f12`.
- Traffic views: `alt+right`/`alt+left` and `alt+,` (→ Dashboard, Apprentice) did not switch views. `alt+shift+w` → sockets, palette `Go to Logger (tool 9)` → all. Crumb menu: palette `folded columns` (`column folded` → `No matching actions`).
- Held: `key ctrl+g h`, `key ctrl+t`, then a request from outside (`curl -x 127.0.0.1:8080 …`), `key shift+f10`, palette `intercepting responses`, `key ctrl+f`.
- Message views: `key j enter`, palette `view: brief` / `view: hex` / `view: raw`, `key tab alt+r`, `key f6`.
- Settings: `key ctrl+g e`, then the section letter. Fields take focus, so press `backtab` before the next letter.
- Tutorial: `key ctrl+g k`, `enter`×3 (Not yet), `esc` → `Tutorial paused · Ctrl+G k continues`, `ctrl+g k` → map. Tour: first-run with Live tips, then `ctrl+g u` (Transmuter), `j` (Jobs), `s` (Signals), `a` (Apprentice). Recast, Held, Map, Findings and Ritual showed no tour.

## 3. Friction log

- **F-KA-01** `focus-unclear`. Right after start nothing shows that the list has focus: no row `▸`, no header rule over the list, and the status line reads `0/20`. `j` moves the list, so it does have focus.
  ```
   0 | Traffic  proxy · 127.0.0.1:9002  / filter…   static  20 │
   1 |    # Method Path                           Status  Size │─ Request ──────
  ```
- **F-KA-02** `hidden-affordance`. The Go menu and Space menu letters for most rows are invisible without colour. Only some rows show a letter (`k Start the tutorial`, `z cast…`, `/ filter`); `Traffic`, `go to id…`, `variables…`, `hooks…` show none. `space g` for go-to-id was a guess.
- **F-KA-03** `inconsistent-binding`. In an opened read-only message, `space` and `?` show the toast `Read-only message` instead of the Space menu or help. Help lists `?` as global. Workaround: `F1` / `alt+;`.
- **F-KA-04** `hidden-affordance`. The Traffic view switcher (`all proxy sockets`) is not shown in the proxy view at 120 (`Traffic  proxy · 127.0.0.1:9002`). No key switches views; `all` is reachable only through the palette's `Go to Logger (tool 9)`.
- **F-KA-05** `no-keyboard-path`. traffic-header-menu (sort/show/hide columns): there is no keyboard way to open it. Help lists only `Click header`.
- **F-KA-06** `focus-unclear` / `hidden-affordance`. At 120 the filter chips are not drawn. After toggling 4xx from the palette the context line reads `Traffic  proxy · GET · 127.0.0.1:9002     4 of 20 flows`: no chip, `/ filter…` gone, nothing names the active filter.
- **F-KA-07** `no-keyboard-path`. The brief/raw/hex/render word on the editor rules can only be changed from the palette (`View: brief`), with no key. The active word can't be read without colour. The Scry toggles (`Request Response / Words Bytes / Side by side Unified`) and the colours accent row have the same problem.
- **F-KA-08** `no-keyboard-path`. Tutorial callout buttons `[ Show me ]`, `[ Back ]`, `[ Skip ]` have no key: `Tab` moves the pane focus underneath, and help lists only `Tutorial: next · Enter`. The tour card `[ Don't show again ]` has no key either (`any key carries on`).
- **F-KA-09** `inconsistent-binding`. Scry `Shift+F12` works in Traffic › proxy but in Traffic › all gives `Nothing to mark as A here · show a response`. This holds at 120 and 80, even with the response pane focused.
- **F-KA-10** `dead-end`. Leaving Held with a pending request (`ctrl+g t`) shows no `Leaving denies…` prompt. The request stays pending (`Intercept on · 1 pending`).
- **F-KA-11** `layout-break`. The Settings › Keymap status line text overlaps: `↓ 885 mRight next · ^G go to …` at 120 and `1 more Right next` at 80.
- **F-KA-12** `inconsistent-binding`. The proxy address differs on one screen and the next: context line `127.0.0.1:9002/9000`, rail `:36863`, quit dialog `127.0.0.1:46255` (cut off as `(t…`), Switch dialog `:38041`, sockets empty state `:38917`, Held `8080`.
- **F-KA-13** `inconsistent-binding`. Copy under the lens shell still uses the classic names: `Select one in HTTP history`, `Select one in Logger`, `Requests show up in Proxy › HTTP history. Set the scope in Target`, `Clear the log? … leaves the Logger / Proxy history`.
- **F-KA-14** `hidden-affordance`. Palette matching depends on word order: `column folded` → `No matching actions`, while `folded columns` works. `save project` ranks `Findings: Save finding text` first, so Enter runs the wrong action silently.
- **F-KA-15** `focus-unclear`. In Settings, section letters stop working once a section is picked, because focus jumps to the fields; a second letter (`q`, `y`) does nothing until `backtab`. The visible letter hints (`h Tutorial`, `v Tools`) also disappear when the list loses focus.
- **F-KA-16** `inconsistent-binding`. On the Oracle Token field the status line says `v show` while the row says `v hide`.
- **F-KA-17** `hidden-affordance`. The Space menu `v pipe… on text` on a selected list row answers `open the message first`, even though the peek or preview already shows the message.
- **F-KA-18** `dead-end`. Tag or note from a Traffic row: `Can't tag this · not a host, service, endpoint or param`. Only Map nodes work.
- **F-KA-19** `inconsistent-binding`. A JSON response renders as `Other · Decoded body` and `F6` says `Only Decoded body can show other here`.
- **F-KA-20** `hidden-affordance`. The convert submenu needed 13 `down` presses; menus have no letter jump. The Held editor menu has no `Selection ▸` submenu, while the Traffic editor menu does.
- **F-KA-21** `inconsistent-binding`. The Forget tutorial dialog says `Y or Tab, Enter forgets · Enter or Esc stays`: Enter is listed for both.
- **F-KA-22** `focus-unclear`. With Mark rows on, the `+` marker replaces the comment `*` marker in the same gutter cell.
