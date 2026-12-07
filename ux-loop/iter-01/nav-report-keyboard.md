# Navigation report — keyboard only — iter-01

Merged from three testers (groups A/B/C), each a fresh agent on its own harness session. Parts kept in `parts/`.

---

## Group A

## Navigation report: keyboard only, group A (session kbA)

Tester: keyboard-only, iteration 1. Sections: Global chrome, First run / startup, Global overlays and menus,
Traffic lens, Held lens, Message views, Settings, Tutorial and tips.
Default start 120x40 (`start`, seeded onboarding, example project). Action count = keys sent after the fresh
launch (a `text:...` typing counts as 1). "Way back" = back to the Traffic list as shown right after start.
Discovery was mostly the help overlay (`?`), which I paged through once at the start to learn the keymap.

### 1. Summary table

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

### 2. Path per surface (harness syntax; each starts from `harness --session kbA start` unless noted)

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

### 3. Friction log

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


---

## Group B

## Navigation report: keyboard, group B (session kbB)

Sections: Map lens, Findings lens, Signals lens, Jobs lens, Dashboard, Extensions and plugin tabs.
Default start 120x40 (`--example`) unless noted. "Way back" = to the Traffic list as shown after start.
Totals (81 ids): **yes 54 · partial 1 · no 2 · n/a 24**.

Discovery key: **hint** = visible on screen (status line, empty state, menu row), **help** = `?` overlay,
**palette** = found by searching `Ctrl+P`, **guess** = guessed, **trial** = trial and error.
Universal way back: `Esc` (close any overlay) then `Ctrl+G t` (2 actions, plus 1 `Esc` per open overlay). It worked from every surface reached.

### 1. Summary table

| id | reached | actions | discovery | way back | 80x24 ok |
|---|---|---|---|---|---|
| map-lens | yes | 2 | palette (`m in Go to menu`), then Ctrl+G from palette `Open navigation menu` | yes, 2 | yes |
| map-surface-tree | yes | 2 | hint | yes, 2 | yes (stray `▀` column with peek, F-KB-25) |
| map-surface-empty | yes (filter-empty) | 5 | help (`/`) | yes, 3 (`x`, Ctrl+G t) | not rechecked |
| map-card-host | yes | 2 | hint (card shown on arrival) | yes, 2 | yes (via peek `v`) |
| map-card-service | yes | 3 | trial | yes, 2 | yes |
| map-card-path | yes | 9 | trial | yes, 2 | yes (peek, then Enter opens full card) |
| map-card-param | yes | 13 | trial (Tab into card, Enter on param row) | yes, 4 | yes |
| map-peek | yes (80x24) | 3 | hint (`v peek`) | yes, 3 | n/a (only <100) |
| map-urls | yes | 8 | trial (node menu row `Show discovered URLs`) | yes, 3 | yes (stays 2 columns, cramped) |
| map-node-menu | yes | 3 | palette (`Open context menu Shift+F10`) | yes, 3 | yes (scrolls, `▾ 1 more`) |
| map-run-submenu | yes | 11 | trial | yes, 4 | not rechecked |
| map-run-confirm | n/a | – | tools not installed | – | – |
| map-run-info | yes | 12 | trial (Enter on `not installed` row) | yes, 4 | not rechecked |
| map-wordlist-picker | n/a | – | ffuf not installed | – | – |
| map-edit-command | n/a | – | no tool installed | – | – |
| map-scan-nmap | yes | 3 | help (`n Scan with nmap…`) | yes, 3 | yes |
| map-rescan-menu | n/a | – | no host scanned before (nmap missing) | – | – |
| map-run-on-shown | n/a | – | needs installed tool | – | – |
| map-origins-dialog | n/a | – | example has a single origin | – | – |
| map-import-scan | yes | 5 | palette (`Import scan… i in Services`) | yes, 3 | yes |
| map-also-scope | n/a | – | needs installed tool | – | – |
| map-out-of-scope-confirm | n/a | – | needs installed tool | – | – |
| map-cred-picker | n/a | – | needs nxc + stored credential (keychain unavailable) | – | – |
| map-session-ffuf | n/a | – | ffuf not installed | – | – |
| map-scope | yes | 5 | palette (`Navigation: Show scope rules`, no key) | yes, 2 | yes |
| map-scope-rule-form | yes | 6 | hint (`a include`) | yes, 3 | yes |
| map-scope-import | yes | 5 | palette (`Import scope rules`) | yes, 3 | yes |
| map-scope-remove-confirm | yes | 6 | hint (`Del remove`) | yes, 3 | not rechecked |
| map-scope-start-confirm | yes | 11 | trial (remove all rules, `a` in the tree) | yes, 3 | not rechecked |
| map-creds | yes | 5 | palette (`Show credentials`) | yes, 2 | yes |
| map-cred-form | yes | 5 | palette (`Add credential…`) | yes, 3 | yes |
| map-cred-delete | n/a | – | keychain unavailable (no D-Bus), no credential can exist | – | – |
| findings-lens | yes | 2 | Go to menu (letter guessed `f`) | yes, 2 | yes |
| findings-list | yes | 3 | hint (empty state `n starts a blank one`) | yes, 2 | yes |
| findings-detail | yes | 3 | hint | yes, 2 | yes (choices truncated, F-KB-26) |
| findings-viewer | yes | 13 | trial (Enter on Evidence row) | yes, 2 | yes |
| findings-cvss-edit | yes | 7 | hint (`Enter sets one`) | yes, 3 | not rechecked |
| findings-status-menu | yes | 6 | hint (`Enter menu`) | yes, 3 | not rechecked |
| findings-duplicates-menu | partial | 13 | hint (`m merge`) | yes, 3 | – |
| findings-list-menu | yes | 5 | palette (Shift+F10) | yes, 3 | yes (detail variant) |
| findings-header-menu | no | 3 strategies | – | – | – |
| findings-export | yes | 8 | trial (list menu row) | yes, 3 | not rechecked |
| findings-import | yes | 7 | trial (list menu row) | yes, 3 | not rechecked |
| findings-delete-confirm | yes | 5 | palette (`Delete finding… Del`) | yes, 3 | not rechecked |
| findings-evidence-remove | yes | 15 | trial (Del on Evidence row) | yes, 3 | not rechecked |
| signals-lens | yes | 2 | Go to menu (letter guessed `s`) | yes, 2 | yes |
| oracle-off | yes | 2 | hint | yes, 2 | yes |
| oracle-consent | n/a | – | turning Oracle on needs Settings + restart; a harness restart drops config; would also need a server | – | – |
| oracle-new-client-confirm | n/a | – | Oracle not running | – | – |
| oracle-interactions | n/a | – | Oracle not running | – | – |
| oracle-interaction-detail | n/a | – | Oracle not running | – | – |
| oracle-payloads-field | n/a | – | Oracle not running | – | – |
| oracle-row-menu | n/a | – | Oracle not running | – | – |
| canary-workbench | yes | 1 | palette (`Open view menu` row shows `Alt+Shift+M`) | yes, 2 | yes |
| canary-new | yes | 2 | hint (`n makes one`) | yes, 3 | yes |
| canary-rename | yes | 5 | help (`F2`) | yes, 3 | not rechecked |
| canary-delete | yes | 5 | help (`Del`) | yes, 3 | not rechecked |
| canary-hit-detail | yes | ~22 | trial (send token via Recast, Tab to Hits) | yes, 2 | not rechecked |
| canary-menu | yes | 2 | palette (Shift+F10) | yes, 3 | not rechecked |
| jobs-lens | yes | 2 | Go to menu (letter guessed `j`) | yes, 2 | yes |
| jobs-tools | yes | 2 | hint | yes, 2 | yes |
| jobs-results | n/a | – | no finished job (no tool installed) | – | – |
| jobs-run-form | yes (non-example project) | 4 (`start --no-example`, Enter, Ctrl+G j, n) | hint | yes, 3 | not rechecked |
| jobs-run-confirm | n/a | – | no tool installed | – | – |
| jobs-cancel-confirm | n/a | – | no job can run | – | – |
| browser-confirm | n/a | – | no DISPLAY (app says so) | – | – |
| browser-strip | n/a | – | browser cannot start | – | – |
| browser-refused-hosts | n/a | – | browser not open (`HEXE's browser is not open`) | – | – |
| browser-reset-confirm | yes | 3 | palette | yes, 3 | not rechecked |
| scans-tasks | yes | 1 | palette/help (`Go to Scanner Alt+Shift+S`) | yes, 2 | yes |
| scans-issue-detail | yes | ~28 | trial (run a reflecting check, Tab to Issues, ↓) | yes, 2 | not rechecked |
| scans-task-menu | yes | ~27 | palette (Shift+F10) | yes, 3 | not rechecked |
| scans-rerun-form | yes | ~27 | hint in task menu (`Shift+R`) | yes, 3 | yes |
| scans-cancel-confirm | n/a | – | every scan finished in under a second against the loopback demo; no running scan to cancel | – | – |
| dashboard | yes | 2 | palette (`Go to Dashboard (tool 1) · l in Space menu`) | yes, 2 | yes |
| extensions | yes | 2 | guess (`Ctrl+G x`; letter not visible) | yes, 2 | yes |
| extensions-row-menu | yes | 4 | palette (Shift+F10) | yes, 3 | not rechecked |
| extensions-operations | yes | 3 | hint (`l loads plugins`; `ops` row in Details) | yes, 2 | yes |
| plugin-tab | yes | 12 | trial (Go to menu › Plugins › `◇ Hosts seen`) | yes, 2 | yes |
| plugin-actions-menu | yes | 13 | palette (Shift+F10) | yes, 3 | yes |
| plugin-row-menu | no | – | the demo view stayed at `0 rows` (Recast casts are not counted, only proxy traffic) | – | – |

### 2. Path per surface (from `harness log`)

Map (fresh `start --cols 120 --rows 40`):
- First tried `?` and searched "go to" / "menu" in the help overlay: help lists the Go to menu letters but not how to open the menu. `Ctrl+U` did not clear the help filter (Backspace needed). Found `Open navigation menu Ctrl+G` by searching "menu" in the palette.
- map-lens / tree / card-host: `key ctrl+g` · `key m`
- map-card-service: + `key down`
- map-card-path: `key ctrl+g` · `key m` · `key down`×7 (on `export GET ?fmt ?from`)
- map-card-param: … · `key right` (no effect, params are not tree rows) · `key tab` · `key down down` · `key enter`
- map-node-menu: on a tree row `key shift+f10` (found in the palette under "menu"; help also lists `.` Pivot)
- map-run-submenu / run-info: on `9001 http`: `key shift+f10` · `key down`×6 · `key right` · `key enter`. The first attempt with 7 downs overshot (disabled rows are skipped).
- map-urls: on service `key shift+f10` · `key end` · `key up up` · `key enter`. The first attempt `up up up` ran `Collapse the whole map` (the `Edit` row looks enabled but is skipped).
- map-scan-nmap: `key ctrl+g` · `key m` · `key n` (from `?` help, section "Services")
- map-import-scan: `key ctrl+p 'text:import'` · `key enter`
- map-scope: tried `tab`, `right`, `alt+right` to reach the context line words (`surface scope creds`); none worked. Palette `Open view menu` exists but has no key. Used `key ctrl+p 'text:show scope rules'` · `key enter`.
- map-scope-rule-form `key a`; remove-confirm `key del`; scope-import palette `Import scope rules`.
- map-scope-start-confirm: `key del` `key y` (0 rules; `a` in the Scope view opened the form, not the confirm) · palette `Show site map` · `key a`.
- map-creds / cred-form: palette `text:credential` · `key enter` (ran `Add credential…`, which also switches to the creds view).
- map-surface-empty: `key /` · `key 'text:zzzz'` · `key enter`.
- map-peek (80x24): `key ctrl+g` · `key m` · `key down`×7 · `key v`.

Findings: `key ctrl+g` · `key f` (empty state) · `key n` (detail, title in edit) · `key 'text:XSS' enter` · `key down` · `key enter` (status menu) · `key esc down down enter` (CVSS) · `key shift+tab` · `key shift+f10` (list menu) · `key end up enter` (export) · `key esc shift+f10 end enter` (import) · `key esc del` (delete). Evidence: `key ctrl+g t down×6 alt+f` · `key alt+f` · `key alt+F` · `key tab` · `key end enter` (viewer) · `key shift+tab` · `key del` (remove evidence). Duplicates: `key tab m` went straight to `Delete F-3 now?`; with two notices (F-4 duplicate of F-3 and of F-2), `m` again went straight to `Delete F-4 now?`, with no list. Header menu: searched the palette for "column", "sort" and "duplicate"; it only lists `Reverse finding sort order Shift+S`, and no key opens a column menu.

Signals: `key ctrl+g` · `key s` (Oracle off). `key enter` did nothing. Palette `Start a new Oracle client` only showed the toast `Oracle off · turn it on in Settings › Oracle`. In Settings › Oracle I set Backend to interactsh and Server URL to a loopback address, which gave `Saved · applies on next start`. The harness cannot restart with the same config, so I stopped there. Canary: `tab`/`right`/`alt+right` don't switch views; palette `Open view menu` showed `canary Alt+Shift+M`; `key alt+M` · `key n` · `key 'text:tok1' enter` · `key f2` (rename) · `key esc del` (delete) · `key esc shift+f10` (menu). Hit: `key ctrl+g t` `key ctrl+r` (nothing: no row selected) · `key down ctrl+r` · `key alt+R` · `key home right×5 'text:?x=cnry_…' ctrl+space` · `key alt+M` · `key tab tab down`.

Jobs: `key ctrl+g` · `key j` · `key n` gave the toast `External tools are unavailable in the example project`. Run form: `start --no-example` · `key enter` (Temporary project) · `key ctrl+g` · `key j` · `key n`. Browser: palette `Open HEXE's browser…` gave `No display`; palette `Reset HEXE's browser profile…` opened the confirm. Scans: `key alt+S` (empty). Scan: `key ctrl+g t down×6 ctrl+r alt+R f9` · `key tab enter` · `key down×8 right` · `key end enter` · `key esc alt+S` · `key shift+f10` (task menu) · `key esc R` (rerun form). Issues: same path with the `Reflected input: unencoded syntax…` check, then `key tab down`.

Dashboard: the Go to menu has no Dashboard row. Palette "dashboard" showed `l in Space menu`. `key space` · `key l`.

Extensions: help listed the Go to menu letters `u c e x`; `key ctrl+g e` opened Settings, `key ctrl+g x` opened Extensions. `key l` (loads 3 plugins) · `key shift+f10` (row menu). Plugin tab: `key ctrl+g` · `key right` · `key down`×6 · `key enter` (`◇ Hosts seen`) · `key shift+f10` (actions menu). To get rows I tried a Recast cast and a curl through the proxy (403); neither added a row.

80x24 pass: replayed Map (tree, peek, card, param card, node menu, nmap, scope, rule form, scope import, creds form, import scan, URLs), Findings (list, detail, viewer, detail menu), Signals (oracle off, canary), Jobs (tools, scans, rerun form), Dashboard (Space `l`), Extensions, and the plugin tab + actions menu. All were reachable with the same keys.

### 3. Friction log

**F-KB-01** `hidden-affordance`: the Go to menu letters are invisible in plain text; only the Learn rows print their letter.
```
┃▸ Traffic              20     Recast                  ┃
┃  Map                   1     Transmuter              ┃
┃  Learn                       nothing pinned          ┃
┃  k Start the tutorial                                ┃
```
Expected a visible letter on each row; `x` for Extensions and `e` for Settings had to be guessed.

**F-KB-02** `hidden-affordance` `inconsistent-binding`: in the Space menu most letters are invisible; some rows print a letter prefix, others don't. The Dashboard is only reachable as `event log` (`l`), a name that doesn't say Dashboard, and the Go to menu has no Dashboard row.
```
  Traffic       25  ▸ recast              / filter            bench          2
  Held           0    ritual              ; search bodies     event log
  Findings       2    z cast…  on text    go to id…           , settings
```

**F-KB-03** `hidden-affordance`: no key switches views inside a lens (Map `surface scope creds`, Signals `oracle canary`, Jobs `tools scans`). Tab/→/Alt+→ do nothing, and the palette entry `Open view menu` has no binding. Scope and creds were reachable only through palette entries with no keys.
```
 Map  surface  scope 1  creds   / filter…    in scope  1 │
```

**F-KB-04** `hidden-affordance`: no status-line hint mentions the node/row menu (Shift+F10); I found it only by searching the palette. Its title is `Pivot · …` even when it is the general menu.

**F-KB-05** `focus-unclear`: in the Map card, after Tab both the tree row and a card row show `▸`. The status line changes, but nothing clearly shows which pane takes ↑↓.
```
 9 |▸          export  GET  ?fmt ?from  │▸ #12  GET  500    641 B  proxy
```

**F-KB-06** `no-keyboard-path`: card cookie rows say `click reveals`; no key to reveal them is shown.
```
  sid    ••• (9)  in 16 requests on this host  click reveals
```

**F-KB-07** `focus-unclear`: disabled menu rows (`Edit` in the node menu) look the same as enabled ones but ↑↓ skips them, so counted moves land on the wrong row (ran `Collapse the whole map` by accident).

**F-KB-08** `inconsistent-binding`: help in the Map lens uses classic names (`Site map`, `Services`); the palette says `i in Services`. Help's Go to menu list shows both `Go to Target (tool 5) … t` and `Go to Traffic … t`.

**F-KB-09** `dead-end`: with a no-match Map filter, the tree is blank with no message while typing; `No matching rows` appears only after Enter.

**F-KB-10** `dead-end`: the credentials form opens although the view says `Keychain unavailable`. The user fills every field and gets an error only on Enter, and the error is cut off.
```
┃ keychain unavailable: no D-Bus session bus (headless, SSH o… ┃
```

**F-KB-11** `dead-end`: the Scope view with 0 rules shows an empty area under the button row, with no hint.

**F-KB-12** `focus-unclear`: on a new finding the Title field is in edit mode but the placeholder is not selected, so typing appends: `New findingXSS`.

**F-KB-13** `focus-unclear`: finding detail rows, Export dialog fields and scope rule form fields have no cursor glyph; the row Enter will act on is shown by colour only.
```
 Title       New findingXSS
 Status      [Draft] Confirmed  False positive  Fixed
 Severity     None [Info] Low  Medium  High  Critical
```

**F-KB-14** `dead-end`: pressing Enter on the CVSS row just to look changes the finding: Severity becomes `follows CVSS (None)`, the version goes from v2 to v3, and the list shows `None 0.0`.

**F-KB-15** `focus-unclear`: Tab order in Findings varies. Once it went list → Detail; another time it went list → Description editor, and my next key (`m`) was typed into the description.
```
━ ▸ Description • ━━━
 m
```

**F-KB-16** `hidden-affordance`: `m merge` goes straight to `Delete F-4 now?` even with two `Possible duplicate` notices; there is no menu to choose the duplicate. A "Merge" key leading to a dialog titled "Delete" is surprising.

**F-KB-17** `no-keyboard-path`: no key or palette entry opens the Findings column/sort (header) menu; `Shift+S` only reverses the order.

**F-KB-18** `dead-end`: with Oracle off, Enter does nothing; palette `Start a new Oracle client` only shows the toast `turn it on in Settings › Oracle`; Settings saves but says `applies on next start`. There is no path to the consent dialog without a restart.

**F-KB-19** `focus-unclear`: the Canary list and the Hits list have no row cursor glyph. After Esc from `Delete canary`, no pane header shows focus (`─ Canaries`; every pane rule is `─`).

**F-KB-20** `hidden-affordance`: canary new/rename are a bare bottom line `New canary label: _`, not a framed dialog; at row 38 it is easy to miss.

**F-KB-21** `focus-unclear`: in Scan tasks, the Issues pane shows task #3's 6 issues while `▸` is on task #1 and the detail reads `Ran · #1`. Issue rows have no cursor glyph.
```
▸   1 ✓ Unhandled boun… param.value q  8/12  0  │━ ▸ Issues (6) · Reflected input: unencoded syntax…
```

**F-KB-22** `dead-end`: toasts outlive the event. `Scanning… · Alt+Shift+S watches results` stays after the scan finished; `Copied canary token` follows into Jobs.

**F-KB-23** `dead-end`: in the example project, `n` in Jobs only shows a toast that tools are unavailable; the run form exists only in a real project (needs a restart without `--example`).

**F-KB-24** `dead-end`: the Dashboard says `No tasks yet · Scans, attacks and tool runs report here` right after a scan ran.

**F-KB-25** `layout-break`: at 80x24 with the peek open, a stray `▀` column appears at the right edge of every Map tree row.
```
 ● ▼ 127.0.0.1                                                 20 ▄▄▄▄▄▄       ▀
     ▼ 9002 http                                               20 ▄▄▄▄▄▄       ▀
```

**F-KB-26** `layout-break`: at 80x24 the finding detail cuts the Status/Severity choices with no ellipsis (`[Draft] Confirmed`, `None [Info] Low  Medium`). At 120x40 the browser reset dialog cuts its text: `Its cookies, logins and history for this project are de…`.

**F-KB-27** `dead-end`: the plugin `Hosts seen` view stays at `0 rows` in the example project. Recast casts are not counted, so its row menu can't be reached.

**F-KB-28** `inconsistent-binding`: the Traffic list starts with no row selected (`0/20`), so `Ctrl+R` gives `Nothing to send` until ↓ is pressed.

**F-KB-29** `hidden-affordance`: on a Map service node, the Space menu's `Act on` column shows `o run ▸  not here`, while the node menu does offer Run.


---

## Group C

## Navigation report · keyboard-only · group C

Session `kbC`, keyboard only (no mouse events). Sections: Apprentice, Recast, Ritual, Insertion points and Quick Cast, Transmuter, Comparer.
Start view = Traffic list right after `harness start` (120x40, no row selected, status `0/20`).
"Way back" = Traffic list via `ctrl+g t` (2 actions) unless noted; it worked from every surface once overlays were closed with `esc`.
Raw log: `ux-loop/harness/run/kbC.log`.

### 1. Summary table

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

### 2. Path per surface (from the harness log, grouped)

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

### 3. Friction log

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
