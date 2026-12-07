# Navigation report — keyboard only — iter-03

Merged from three testers (groups A/B/C), each a fresh agent on its own harness session. Parts kept in `parts/`.

---

## Group A

## Navigation report: keyboard only, group A (session kbA3), iteration 3

Tester: keyboard only. Sections: Global chrome, First run / startup, Global overlays and menus,
Traffic lens, Held lens, Message views, Settings, Tutorial and tips.
Default start is 120x40 (`start`, onboarding seeded, example project). The action count is the number of keys sent
after a fresh launch; a `text:...` typing counts as 1. "Way back" means back to the Traffic list as it is right after
start. Outside traffic (curl or a small WebSocket client through the proxy) is marked `+curl` / `+ws` and is not counted.

Environment notes: port 8080 was taken by another session, so a fresh `--first-run --no-example` start showed
`✗ Proxy not started: port in use`. For live traffic I used a temporary project, set Settings › Proxy › Listen address
to `127.0.0.1:0` and ran `Restart proxy` from the palette (5 keys of setup, listed as "setup" below). The example
project's proxy refuses every host except the demo shop (`403 … the example project reaches only the demo shop`), so
WebSocket traffic was only possible in the temporary project.

### 1. Summary table

| id | reached | actions | discovery | way back (actions) | 80x24 ok |
|---|---|---|---|---|---|
| context-line | yes | 0 | visible | yes, 0 | yes |
| status-line | yes | 0 | visible | yes, 0 | partial: Settings status cut mid-word (`Intercept· ^G go to`) |
| rail | yes | 0 to see (160 cols); 3 to focus (`ctrl+p text:focus the rail enter`) | visible; focus by palette | yes, `↑`/`↓` picks a lens | n/a (≥150 only) |
| rail-bench | yes | 0 (160 cols) | visible | yes, 0 | n/a |
| toast | yes | 3 (`space y enter`) | visible letter | yes, 0 | yes. Shown in the status line, not bottom-right |
| too-small | yes | 1 (`resize 50 14`) | n/a | yes, resize | n/a |
| lens-default-note | yes | 1 (`start --no-example`, `enter`) | visible | yes, Enter | yes |
| startup-open-project | yes | 0 (`--first-run --no-example`) | visible | yes, Enter | yes |
| walkthrough-authorized | yes | 1 | visible | yes | yes |
| terminal-choice | yes | 2 | visible | yes | yes. Still `(best guess)`, not `(detected)` |
| colours-choice | yes | 3 | visible | yes | yes |
| tutorial-question | yes | 4 | visible | yes | yes |
| walkthrough-certificate | yes | 6 (`down enter`) | visible | yes | yes |
| walkthrough-proxy | yes | 7 | visible | yes | yes |
| walkthrough-check | yes | 8; `seen` needed setup + palette `walkthrough` reopen +curl | visible / palette | yes, Enter | yes |
| command-palette | yes | 1 (`ctrl+p`) | status hint | yes, Esc | yes |
| help-overlay | yes | 1 (`?`); `Elsewhere · not active in this pane` shown when the search hits another context (`text:rail`) | status hint | yes, Esc | yes |
| go-menu | yes | 1 (`ctrl+g`) | status hint | yes, Esc | yes |
| mode-menu | yes | 1 (`f8`) | status hint | yes, Esc | yes |
| space-menu | yes | 1 (`space`) | status hint | yes, Esc | yes |
| space-menu-act-marked | yes | 6 (`f8 m space k space alt+;`); Enter in Mark rows opens a `┏ Act on 2 marked` menu (5) | status hint `Enter act` / `M-; menu` | yes, Esc Esc | yes, but `Enter act` hint dropped at 80 |
| go-to-id-prompt | yes | 2 (`space g`) | visible letter | yes, Esc | yes |
| quit-dialog | yes | 1 (`ctrl+q`) | status hint | yes, Esc | yes |
| context-menu-editor | yes | 2 (`tab shift+f10`) | help screen | yes, Esc | yes, via `enter shift+f10` (no preview pane at 80, so `tab shift+f10` gives the row menu) |
| context-menu-convert-sub | yes | 9 (`ctrl+r alt+shift+r shift+end shift+f10 c c c c right`) | trial-and-error (letter cycling) | yes, Esc Esc `ctrl+g t` | not retried |
| pivot-menu-section | yes | 1 (`shift+f10`) | status hint `. pivot` | yes, Esc | yes |
| pivot-popup | yes | 1 | status hint | yes, Esc | yes. Title `request #20`, not `Pivot · …` |
| copy-as-menu | yes | 2 (`space y`) | visible letter | yes, Esc | not retried |
| recipe-apply-menu | yes | 10 (`tab shift+end shift+f10 s s s s right down enter`) | trial-and-error | yes, Esc | not retried |
| recipe-preview | yes | 11 (+`enter`) | trial-and-error | yes, Esc | not retried |
| pipe-to-shell-prompt | yes | 4 (`tab shift+end alt+; v`) | Space menu letter | yes, Esc | not retried |
| variables-view | yes | 3 (`ctrl+p text:variables enter`) | palette (Space row `variables…` has no letter) | yes, Esc | not retried |
| set-variable-prompt | yes | 5 (`tab shift+end ctrl+p text:set variable enter`) | palette | yes, Esc | not retried |
| hooks-menu | yes | 3 (`ctrl+p text:hook enter`) | palette | yes, Esc | not retried |
| entity-tags-dialog | yes | 5 (`ctrl+g m ctrl+p text:add a tag enter`) | palette | yes, Esc `ctrl+g t` | not retried |
| entity-note-dialog | yes | 5 (`ctrl+g m ctrl+p text:edit the note enter`) | palette | yes, Esc `ctrl+g t` | not retried |
| scry-side-by-side | yes | 4 (`shift+f12 k k ctrl+f12`) | status hint after `shift+f12` | yes, Esc | partial: opens Unified at 80 |
| scry-unified | yes | 5 (+`u`) | in-overlay hint | yes, Esc | yes |
| scry-identical | yes | 8 (`k k shift+f12 space g text:10 enter ctrl+f12`) | trial-and-error | yes, Esc | not retried |
| project-picker-open | yes | 3 (palette) | palette | yes, Esc | not retried |
| project-picker-new | yes | 3 (palette) | palette | yes, Esc | not retried |
| project-save-as | partial | temporary project: 3 (`ctrl+p text:save project enter`) after open | palette / start hint | yes, Esc | not retried. A `Save project as` picker, not a `Save project as?` modal. In the example project it answers `unavailable` although the start hint offers it |
| project-switch-confirm | yes | 5 (`ctrl+p text:new project enter text:proj1 enter`) | palette | yes, Esc | not retried |
| close-example-confirm | yes | 2 (`ctrl+g y`) | visible letter | yes, Esc | yes |
| traffic-lens | yes | 0 | visible | – | yes |
| traffic-proxy-list | yes | 0 | visible | – | yes |
| traffic-all-list | yes | 2 (`alt+v enter`) | help / Space `views…` (no letter) | yes, `alt+shift+h` | not retried |
| traffic-sockets-list | yes | 1 (`alt+shift+w`) +ws in a temporary project | view menu | yes, `alt+shift+h` | not retried. Header reads `4 messages`, not `▸ WebSockets history · N` |
| traffic-socket-message | yes | 3 (`alt+shift+w j enter`) +ws | status hint `Enter open` | yes, Esc / `alt+shift+h` | not retried |
| traffic-filter-field | yes | 1 (`/`) | status hint | yes, Esc | yes |
| traffic-chip-filters | yes | 4 (`ctrl+p text:4xx down enter`) | palette | yes, `x` | not retried. Chip `● 4xx` (bold reverse) + `clear` now shown at 120 |
| traffic-body-search | yes | 2 (`space ;`) | visible letter | yes, Esc / `x` | not retried |
| traffic-peek | yes (80x24) | 1 (`v`) | status hint | yes, `v` | yes |
| traffic-exchange-preview | yes | 0 | visible | yes, 0 | n/a |
| traffic-exchange-open | yes | 1 (`enter`) | status hint | yes, Esc | yes |
| traffic-row-menu | yes | 1 (`shift+f10`) | status hint | yes, Esc | yes (`▾ 4 more`) |
| traffic-header-menu | yes | 1 (`shift+f6`) | row menu | yes, Esc | yes |
| traffic-crumb-menu | yes | 3 (`ctrl+p text:folded enter`) | palette (no crumb drawn at 120) | yes, Esc | not retried |
| traffic-delete-confirm | yes | 1 (`delete`); `Delete N requests…` via Mark rows Enter | row menu | yes, Esc | yes |
| traffic-comment-edit | yes | 1 (`c`) | row menu | yes, Esc / Enter | yes |
| traffic-mark-rows | yes | 2 (`f8 m`) | visible menu letter | yes, Esc | yes |
| logger-clear-confirm | yes | 5 (`alt+v enter ctrl+p text:clear the log enter`) | palette | yes, Esc | not retried |
| logger-paused | yes | 3 (`alt+v enter p`) | help | yes, `p` | not retried. `paused` chip; `resume  clear…` not drawn |
| held-lens | yes | 2 (`ctrl+g h`) | Go menu | yes, `ctrl+g t` | yes |
| held-off | yes | 2 | visible | yes | yes |
| held-waiting | yes | 3 (`ctrl+t`) | in-view hint | yes | not retried |
| held-request | yes | 3 +curl | in-view hint | yes, `ctrl+f` | not retried |
| held-response | yes | 7 (`ctrl+g h ctrl+t ctrl+p text:intercepting responses enter` +curl `ctrl+f`) | palette | yes, `ctrl+f` | not retried |
| held-ws-message | yes | 6 (`ctrl+g h ctrl+t ctrl+p text:intercepting websocket messages to the server enter` +ws `ctrl+f`) | palette | yes, `ctrl+f` | not retried |
| held-editor-menu | yes | 4 +curl (`… shift+f10`) | help | yes, Esc | not retried |
| held-leave-confirm | no | – | – | – | `ctrl+g t` with 1 pending leaves without a prompt (request stays pending). `ctrl+t` with 1 pending turns intercept off and forwards it silently |
| message-editor | yes | 1 (`enter`) | status hint | yes, Esc | yes. Position format differs per place (`1:1`, `1:1 · 0/891 B`, `Ln 1, Col 1 · 0/0 B`) |
| message-brief | yes | 4 (`enter ctrl+p text:view: brief enter`) | palette | yes | yes (peek uses brief) |
| message-raw | yes | 1 (default) | visible | yes | yes |
| message-hex | yes | 4 (`enter ctrl+p 'text:view: hex' enter`) | palette | yes | not retried. ASCII column cut with `›` at 120 |
| message-render | yes | 3 (`enter tab alt+r`) | status hint `M-R` after focus | yes, `alt+r` | not retried |
| render-states | no | ~12 | – | – | `F6` cycles HTML text / source / decoded body only. Settings › Render › HTML set to `html.chromium` (saved) is never offered and no unavailable state shows |
| message-truncated | yes | setup +curl (3.8 MiB) + 3 (`j enter tab`) | status line `Showing first 256 KiB of 3.8 MiB` | yes, Esc | not retried |
| settings | yes | 2 (`ctrl+g e`) | Go menu | yes, `ctrl+g t` | partial: `Project`/`Files` cut at 24 rows |
| settings-section | yes | 3 (`ctrl+g e m`) | underlined letter | yes | yes |
| settings-readonly-sections | yes | 2 | visible | yes | partial (cut) |
| settings-problems | n/a | – | – | – | no config problems in a fresh config |
| settings-keymap | yes | 3 (`ctrl+g e y`) | underlined letter | yes | status overlap at 120 |
| settings-wordlists | yes | 3 (`ctrl+g e w`) | underlined letter | yes | not retried |
| settings-apprentice | yes | 3 (`ctrl+g e a`) | underlined letter | yes | not retried |
| settings-guard | yes | 6 (`ctrl+g e p down down space`) | visible `asks` | yes, Esc | not retried |
| settings-api-key-remove | n/a | ~20 | – | – | no keychain here; `HEXE_KEYCHAIN=memory` refused: `API key not saved · … is for testing only (debug builds)` |
| settings-secret | yes | 9 (`ctrl+g e l down down enter text:secret99 enter v`) | visible `v show` | yes | not retried. Now masked while typing and after save |
| tutorial-forget-confirm | yes | 5 (`ctrl+g e h end enter`) | visible button | yes, Esc | not retried |
| tutorial-map | yes | 5 (`ctrl+g k esc ctrl+g k`) | toast `Ctrl+G k continues` | yes, Esc | not retried |
| tutorial-callout | yes | 2 (`ctrl+g k`) | Go menu letter | yes, Esc | n/a (strip instead) |
| tutorial-strip | yes (80x24) | 2 (`ctrl+g k`) | visible | yes, Esc | chapter name and leads count cut off |
| tutorial-not-yet | yes | 5 (`ctrl+g k enter enter enter`) | – (Enter = Next found by trial) | yes | not retried |
| tutorial-last | yes | 26 (`ctrl+g k`, 8× `ctrl+p text:skip this chapter enter`) | palette | yes, Esc — but Insertion mode is left on | not retried |
| practice-tasks | yes | 2 (`ctrl+g b`) | visible letter | yes, Esc | not retried |
| first-visit-tour | yes | first run (9, Live tips) + `ctrl+g u` | – | yes, any key | not retried |
| live-tip | yes | first run (9) + `ctrl+g u tab text:hello shift+home` | – | yes, any key | not retried |
| example-restart-confirm | no | – | – | – | Tutorial map `[ Start over ]` unreachable; Settings › Tutorial `[ Open example project ]` and the palette's `Open example project` answer `This is the example project` |

Counts (98 ids): **yes 92, partial 1, no 3, n/a 2**.

### 2. Path per surface (harness syntax; each from `harness --session kbA3 start` unless noted)

- **Global chrome:** `start --cols 160` shows the rail. `tab`/`backtab` cycle list → response → request only. `ctrl+p 'text:focus the rail' enter` focuses it (status still says `Traffic`); `down` immediately switches to Held. Toast: `key space y enter` → status `Copied URL · via terminal (OSC 52)`. too-small: `resize 50 14`. Lens note: `start --no-example`, `enter`.
- **First run:** `start --first-run --no-example`, `enter` (Temporary) → walkthrough 1 (with `✗ Proxy not started: port in use` here), `enter` → `Your terminal`, `enter` → `Your colours`, `enter` → `Welcome to HEXE`, `down enter` → 2 of 4, `enter` → 3 of 4, `enter` → 4 of 4, `enter` → main. Setup for live traffic: `ctrl+g e tab enter ctrl+a 'text:127.0.0.1:0' enter`, `ctrl+p 'text:restart proxy' enter`, then `ctrl+p text:walkthrough enter enter enter enter` → 4 of 4; curl → `✓ Browser first request seen · 127.0.0.1`.
- **Tour / tip:** after first run (Live tips), `ctrl+g u` → `┏ Tour · Transmuter`; `tab` dismisses it. `text:hello shift+home` → band `─ Tip ─ Select bytes and Cast Settings decodes them. Press palette › Pivot (next actions)…`. The same tip shows after `shift+end` in a Traffic response.
- **Overlays:** `ctrl+p`, `?`, `ctrl+g`, `f8`, `space`, `ctrl+q`. Act on marked: `f8 m`, `space k space`, `alt+;` (or `esc enter` → `┏ Act on 2 marked` menu). Go to id: `space g`.
- **Convert:** `ctrl+r` (toast `Sent to Recast #1 · Alt+Shift+R shows it`), `alt+shift+r shift+end shift+f10`, `c` ×4 cycles Create finding → Cut → Copy → Convert selection, `right` → `URL-decode / URL-encode key characters / Base64-…`.
- **Recipe:** `tab shift+end shift+f10`, `s` ×4 (Send to Recast → Ritual → Transmuter → Selection), `right` → `Pipe to shell… / Transmute with recipe… / Set variable…`, `down enter` → `┏ Transmute 45 B with`, `enter` → `┏ Recipe url-encode · 45 B → 65 B`.
- **Pipe:** `tab shift+end alt+; v`, `text:cat enter` → `┏ Pipe · exit 0 · 1 ms`, stdout 45 B (the selection). The field keeps the last command.
- **Variables / hooks / tags / note / projects:** palette as in the table. A Traffic row still answers `Can't tag this · not a host, service, endpoint or param`.
- **Scry:** `shift+f12` (status `A set · ^F12 compare · Sh-F12 clear`), `k k ctrl+f12`, `u`. Identical: A on #18, B #10 → `identical` / `Identical responses`.
- **Traffic:** `alt+v enter` (all), `alt+shift+w` (sockets), `/`, `ctrl+p text:4xx down enter` (chip `● 4xx clear`), `space ;` (`/ bodies: url, host or header …`), `enter`/`esc`, `shift+f10`, `shift+f6`, `ctrl+p text:folded enter`, `delete`, `c`, `f8 m`. Logger: `alt+v enter p`, `ctrl+p 'text:clear the log' enter`.
- **WebSocket (temporary project, setup):** a WebSocket handshake + 2 frames through the proxy, then `ctrl+g t alt+shift+w` → 4 rows, `j enter` → `━ ▸ Message #1 → server · text · 5 B`. Held: `ctrl+g h ctrl+t`, `ctrl+p 'text:intercepting websocket messages to the server' enter`, +ws → handshake held, `ctrl+f` → `▸ Intercept · WebSocket message to server 1 of 1`.
- **Held:** `ctrl+g h ctrl+t` +curl → `▸ Intercept · request 1 of 1`, `shift+f10` → editor menu (no `Selection ▸` row). Responses: `ctrl+p 'text:intercepting responses' enter`, +curl, `ctrl+f` → `Intercept · response 1 of 1`.
- **Message views:** `enter`, `ctrl+p 'text:view: brief' enter`, `ctrl+p 'text:view: hex' enter`, `tab alt+r`, `f6`. Render-state attempt: `ctrl+g e r down×5 right right` (HTML → `html.chromium`, saved), back to the exchange, `alt+r`, `f6` ×4: never Chromium. Truncated: 3.8 MiB response, `j enter tab` → status `Showing first 256 KiB of 3.8 MiB`.
- **Settings:** `ctrl+g e` then a section letter (fields take focus; `backtab` before the next letter). Guard `p down down space`. Secret `l down down enter text:secret99 enter v`. Forget `h end enter`.
- **Tutorial:** `ctrl+g k`; `enter` = Next (no hint); `enter` on step 3 → `Not yet · ↑ moves the selection in the list`; one `esc` → `Tutorial paused · Ctrl+G k continues`; `ctrl+g k` → map. 8× `ctrl+p 'text:skip this chapter' enter` → `┏ Tutorial complete`.

### 3. Friction log

- **F-KA-01** `no-keyboard-path`. Tutorial callout buttons show no key; the status line shows only `Esc leave`. Enter turned out to be Next; Show me / Back / Skip need the palette.
  ```
   ┃ [ Show me ]                     [ Next ]  [ Back ]  [ Skip ] ┃
   Tutorial │ Temporary · Save project as… keeps it            Esc leave
  ```
- **F-KA-02** `no-keyboard-path`. Tutorial map: `Tab`, `→`, `s` keep `[ Continue ]` filled; `[ Start over ]`/`[ Close ]` unreachable. The palette and Settings › Tutorial `[ Open example project ]` both answer `This is the example project`, so `example-restart-confirm` stays unreached.
- **F-KA-03** `inconsistent-binding`. The example project's start hint says `Temporary · Save project as… keeps it`; running it says `Save project as is unavailable in the example project`.
- **F-KA-04** `inconsistent-binding`. Live tip text unchanged: `Select bytes and Cast Settings decodes them. Press palette › Pivot (next actions) to pivot on them.` Settings › Tutorial repeats it.
- **F-KA-05** `dead-end`. Palette `4xx` still ranks `Ritual: Toggle results filter: 4xx` first.
- **F-KA-06** `inconsistent-binding`. In an opened read-only message `?` toasts `Read-only message` instead of opening help.
- **F-KA-07** `dead-end`. Leaving Held with 1 pending: no `Leaving denies…` prompt. `ctrl+t` with 1 pending forwards it silently.
- **F-KA-08** `focus-unclear`. After `ctrl+g e r` the fields have focus; `tab` moved focus back to Sections without a visible change I noticed, `down×5` moved to Findings, and `right right` changed and **saved** `Duplicate similarity` (`✓ Saved … ^Z undoes`).
- **F-KA-09** `layout-break`. Settings › Keymap status: `↓ 887Right next · F8 mode`.
- **F-KA-10** `layout-break`. Request hex view at 120: ASCII column cut, each line ends in `›`.
- **F-KA-11** `hidden-affordance`. brief/raw/hex are palette-only (`Navigation: View: brief`, no key). `Alt+V` in an editor opens the Traffic views; `M-V` is absent from the list's status hints.
- **F-KA-12** `inconsistent-binding`. Sockets context line is inline (`Traffic ▾ all  proxy  sockets`) while others use `proxy ▾`; empty state says `Alt+Shift+H HTTP history`.
- **F-KA-13** `inconsistent-binding`. Classic names in lens copy: `Requests show up in Proxy › HTTP history. Set the scope in Target`, `Select one in HTTP history`, `leaves the Logger`.
- **F-KA-14** `focus-unclear`. After Esc from an opened exchange, the right column's `#20 · proxy · time` header is blank.
- **F-KA-15** `modal-trap`. Skipping chapters leaves Insertion mode on: the Settings chapter shows `Insertion mode · Tab next…`; after `Tutorial complete` the status reads `INSERTION 2/9 param.value`.
- **F-KA-16** `inconsistent-binding`. Editor position: `1:1` (opened exchange), `1:1 · 0/891 B` (preview), `Ln 1, Col 1 · 0/0 B` (Transmuter), `1:1 · 5 B sel`.
- **F-KA-17** `layout-break`. 80x24: tutorial strip drops chapter and leads; Settings `Project`/`Files` cut; status `Intercept· ^G go to` with the scry `A set` chip carried into Settings.
- **F-KA-18** `inconsistent-binding`. Go menu says `k Start the tutorial` while paused; toast says `Ctrl+G k continues`.
- **F-KA-19** `hidden-affordance`. Space menu rows without a letter: `views…`, `modes…`, `variables…`, `hooks…`, `mark response as A`, `compare with A`. Editor menus have no marked letters (first-letter cycling works: `c`×4).
- **F-KA-20** `hidden-affordance`. The rail can't be reached with Tab; only palette `Focus the rail`.
- **F-KA-21** `dead-end`. Proxy port taken at first start: step 3 says change it in Settings, but the walkthrough is modal; I had to finish it, edit Settings, `Restart proxy`, then reopen via palette. Settings still showed `Proxy ↻ restart to apply` after the restart.
- **F-KA-22** `dead-end`. Render: `html.chromium` saved in Settings is never offered by `F6`, and no `no engine`/`unavailable` line appears.
- **F-KA-23** `hidden-affordance`. Body search placeholder reads `bodies: url, host or header …` (mixes both searches).
- **F-KA-24** `hidden-affordance`. Mark rows at 80: `Enter act` hint dropped; the Act menu is then unnamed.

### 4. Regressions vs `ux-loop/iter-02/parts/nav-report-keyboard.A.md`

Worse:
- None in reach or action count. New friction only: Save-as hint contradiction (F-KA-03), Insertion mode leaking from the tutorial (F-KA-15), Settings value changed by a focus slip (F-KA-08).

Better:
- traffic-chip-filters: partial → yes; `● 4xx` chip and `clear` now drawn at 120, one fewer key (5 → 4).
- rail: partial → yes (palette `Focus the rail`).
- context-menu-convert-sub: 15 → 9 (first-letter cycling reaches `Convert selection`).
- recipe-apply-menu 11 → 10, recipe-preview 12 → 11 (letter cycling to `Selection`).
- tutorial: one Esc pauses (was two); tutorial-map 6 → 5 keys.
- settings-secret: masked while typing and after save; reveal by `v` only.
- help-overlay: `Elsewhere · not active in this pane` section appears in search results.
- After first run, `j` selects the single new row (F-KA-22 of iter-02 fixed).
- traffic-sockets-list, traffic-socket-message, held-ws-message, message-truncated: reached this time because I generated WebSocket and large-body traffic (test setup, not an app change).


---

## Group B

## Navigation report: keyboard, group B (session kbB3), iter-03

Sections: Map lens, Findings lens, Signals lens, Jobs lens, Dashboard, Extensions and plugin tabs.
Default start 120x40 (`--example`) unless noted. "Way back" = to the Traffic list as shown after start.
Totals (82 ids): **yes 57 · partial 1 · no 0 · n/a 24**.

Discovery key: **hint** = visible on screen (status line, empty state, menu row, highlighted menu letter), **help** = `?` overlay,
**palette** = found by searching `Ctrl+P`, **guess** = guessed, **trial** = trial and error.
Universal way back: `Esc` (once per open overlay) then `Ctrl+G` `t` (2 actions after overlays). It worked from every surface reached.
Action counts are from a fresh launch; `text:…` counts as 1 action. The example's demo site port differs per session (9001, 9004).

### 1. Summary table

| id | reached | actions | discovery | way back | 80x24 ok |
|---|---|---|---|---|---|
| map-lens | yes | 2 | hint (Go to letter `M`) | yes, 2 | yes |
| map-surface-tree | yes | 2 | hint | yes, 2 | yes (stray `▀` column with peek, F-KB-14) |
| map-surface-empty | yes (filter-empty) | 4 | trial (`/`; no `/ filter…` hint in the 120-col context line, F-KB-02) | yes, 3 | not rechecked |
| map-card-host | yes | 2 | hint (card shown on arrival) | yes, 2 | yes (peek) |
| map-card-service | yes | 3 | trial | yes, 2 | yes (peek) |
| map-card-path | yes | 9 | trial | yes, 2 | yes (peek, Enter opens full card) |
| map-card-param | yes | 12 | trial (Tab into card, ↓, Enter) | yes, 3 | yes (header has no gap, F-KB-15) |
| map-peek | yes (80x24) | 4 | hint (`v peek` in the 80-col status line) | yes, 3 | n/a (only <100) |
| map-urls | yes | 8 | trial (`r` menu › `Show discovered URLs`) | yes, 3 | yes |
| map-node-menu | yes | 4 | help/palette (`Shift+F10`); no status hint | yes, 3 | yes (`▾ 4 more`) |
| map-run-submenu | yes | 8 | hint (`r run` in status line), then ↓↓↓ → | yes, 4 | not rechecked |
| map-run-confirm | n/a | – | no tool installed | – | – |
| map-run-info | yes | 9 | trial (Enter on a `not installed` row) | yes, 4 | not rechecked |
| map-wordlist-picker | n/a | – | ffuf not installed | – | – |
| map-edit-command | n/a | – | no tool installed | – | – |
| map-scan-nmap | yes | 3 | help (`n Scan with nmap…`); Space row has no letter | yes, 3 | not rechecked |
| map-rescan-menu | n/a | – | no host scanned (nmap missing) | – | – |
| map-run-on-shown | n/a | – | needs installed tool | – | – |
| map-origins-dialog | n/a | – | example has a single origin | – | – |
| map-import-scan | yes | 3 | help (`i Import scan…`); Space row has no letter | yes, 3 | not rechecked |
| map-also-scope | n/a | – | needs installed tool | – | – |
| map-out-of-scope-confirm | n/a | – | needs installed tool | – | – |
| map-cred-picker | n/a | – | needs nxc + stored credential | – | – |
| map-session-ffuf | n/a | – | ffuf not installed | – | – |
| map-scope | yes | 5 | prior knowledge `Alt+V` (no `M-V` hint on the Map surface, F-KB-01) | yes, 2 | yes |
| map-scope-rule-form | yes | 6 | hint (`a include`) | yes, 3 | yes |
| map-scope-import | yes | 8 | palette (`Target: Import scope rules`, no key) | yes, 3 | not rechecked |
| map-scope-remove-confirm | yes | 6 | guess (`Del`; not in the Scope status hints) | yes, 3 | not rechecked |
| map-scope-start-confirm | yes | 10 | trial (remove the rule, back to surface, `a`) | yes, 3 | not rechecked |
| map-creds | yes | 6 | view menu (Alt+V) row | yes, 2 | yes |
| map-cred-form | n/a | – | keychain unavailable (no D-Bus); `a` gives a toast | – | – |
| map-cred-delete | n/a | – | keychain unavailable | – | – |
| findings-lens | yes | 2 | hint (Go to letter `F`) | yes, 2 | yes |
| findings-list | yes | 3 | hint (`n starts a blank one`) | yes, 2 | yes |
| findings-detail | yes | 3 | hint | yes, 2 | yes (choices cut, F-KB-16) |
| findings-viewer | yes | 6 | trial (Enter on Evidence row) | yes, 2 | yes |
| findings-cvss-edit | yes | 8 | hint (`Enter sets one`) | yes, 3 | not rechecked |
| findings-status-menu | yes | 7 | hint (`s status` / `Enter`) | yes, 3 | not rechecked |
| findings-duplicates-menu | partial | 9 | hint (`m merge` on a Notice row) | yes, 3 | – |
| findings-list-menu | yes | 7 | help/palette (Shift+F10) | yes, 3 | not rechecked |
| findings-header-menu | yes | 8 | list menu row `Columns and sort… Shift+F6` | yes, 3 | not rechecked |
| findings-export | yes | 11 | trial (list menu row) | yes, 3 | not rechecked |
| findings-import | yes | 10 | trial (list menu row) | yes, 3 | not rechecked |
| findings-merge-confirm | yes | 5 | hint (`m merge`) | yes, 3 | not rechecked |
| findings-delete-confirm | yes | 7 | list menu (`Delete finding… Del`) | yes, 3 | not rechecked |
| findings-evidence-remove | yes | 8 | hint (`Del remove` on Evidence row) | yes, 3 | not rechecked |
| signals-lens | yes | 2 | hint (Go to letter `S`) | yes, 2 | yes |
| oracle-off | yes | 2 | hint | yes, 2 | yes |
| oracle-consent | n/a | – | turning Oracle on needs Settings + restart and a server | – | – |
| oracle-new-client-confirm | n/a | – | palette `Start a new Oracle client` only toasts `Oracle off` | – | – |
| oracle-interactions | n/a | – | Oracle not running | – | – |
| oracle-interaction-detail | n/a | – | Oracle not running | – | – |
| oracle-payloads-field | n/a | – | Oracle not running | – | – |
| oracle-row-menu | n/a | – | Oracle not running | – | – |
| canary-workbench | yes | 5 (or 3 with `Alt+Shift+M`) | view menu (Alt+V; rows now show `Alt+Shift+M`) | yes, 2 | yes |
| canary-new | yes | 6 | hint (`n makes one`, `n new`) | yes, 3 | yes |
| canary-rename | yes | 9 | menu row (`Rename canary F2`); not in status hints | yes, 3 | not rechecked |
| canary-delete | yes | 9 | menu row (`Del`) | yes, 3 | not rechecked |
| canary-hit-detail | yes | ~34 | trial (type token into Recast request, cast, `Alt+Shift+M`, Tab Tab ↓) | yes, 2 | not rechecked |
| canary-menu | yes | 9 | help/palette (Shift+F10) | yes, 3 | not rechecked |
| jobs-lens | yes | 2 | hint (Go to letter `J`) | yes, 2 | yes |
| jobs-tools | yes | 2 | hint | yes, 2 | yes |
| jobs-results | n/a | – | no finished job (no tool installed) | – | – |
| jobs-run-form | yes (non-example project) | 6 (`start --no-example`, Enter, Esc lens note, Ctrl+G, j, n) | hint (`In your own project n runs one`) | yes, 3 | not rechecked |
| jobs-run-confirm | n/a | – | no tool installed | – | – |
| jobs-cancel-confirm | n/a | – | no job can run | – | – |
| browser-confirm | n/a | – | `HEXE's browser cannot start · see Tools` | – | – |
| browser-strip | n/a | – | browser cannot start | – | – |
| browser-refused-hosts | n/a | – | browser not open | – | – |
| browser-reset-confirm | yes | 8 | palette | yes, 3 | not rechecked |
| scans-tasks | yes | 5 (or 1 with `Alt+Shift+S`) | view menu row (shows `Alt+Shift+S`) | yes, 2 | yes |
| scans-issue-detail | yes | ~29 | trial (run a reflecting check, `Alt+Shift+S`, Tab, ↓) | yes, 2 | not rechecked |
| scans-task-menu | yes | ~27 | help/palette (Shift+F10) | yes, 3 | not rechecked |
| scans-rerun-form | yes | ~28 | menu row (`Shift+R`) | yes, 3 | not rechecked |
| scans-cancel-confirm | n/a | – | loopback scans finish in under a second | – | – |
| dashboard | yes | 2 | palette (`Go to Dashboard (tool 1) · l in Space menu`) | yes, 2 | yes |
| extensions | yes | 2 | hint (Go to letter `x`) | yes, 2 | yes |
| extensions-row-menu | yes | 4 | help/palette (Shift+F10) | yes, 3 | not rechecked |
| extensions-operations | yes | 3 | hint (`l loads plugins`; `ops` row in Details) | yes, 2 | yes |
| plugin-tab | yes | 13 | trial (Go to › Plugins › `◇ Hosts seen`, no letter) | yes, 2 | yes |
| plugin-actions-menu | yes | 14 | help/palette (Shift+F10) | yes, 3 | not rechecked |
| plugin-row-menu | yes | 15 + 1 external `curl` through the proxy | trial (the 20 example rows are not counted; one proxied request to the right port adds a row) | yes, 3 | not rechecked |

### 2. Path per surface (from `harness log`)

Map (fresh `start --cols 120 --rows 40`):
- map-lens / tree / card-host: `key ctrl+g` · `key m`.
- map-card-service: + `key down`. map-card-path: + `key down`×6 more (on `export GET ?fmt ?from`).
- map-card-param: … · `key tab` · `key down` · `key enter`. Esc goes back to the path card.
- map-node-menu: on the service row `key shift+f10` (title `127.0.0.1:9001`, pivots then two blank rows, then actions).
- map-run-submenu / run-info: on the service row `key r` (status hint `r run`) opens the menu **without** pivots and with the cursor on `Include in scope`; `key down down down` (Undo is skipped) · `key right` → `ffuf: common paths / raft-small directories  not installed` · `key enter` → `ffuf is not installed` with install command. Via Shift+F10 the same took 11.
- map-urls: `key r` · `key end up up` · `key enter` → `▸ Map › 127.0.0.1:9001 › URLs`, `/backup 200`.
- map-surface-empty: `key /` · `key 'text:zzzz'` → `0 of 1`, `1 host hidden by the filter / edit · x clear filters`. The 120-col context line showed no `/ filter…` before pressing `/`.
- map-scan-nmap `key n`, map-import-scan `key i` (both listed in `?` help under "Services"; the Space menu rows `scan with nmap…` / `import scan…` have no letter).
- map-scope: `key alt+v` (view menu `surface / scope 1 / creds`, no letters, no keys) · `key down enter`. `Include (1)` heading now shown on first render.
- map-scope-rule-form `key a` (`Add include rule`); remove-confirm `key del`; scope-import: `i`, Tab, the Space menu: nothing; `key ctrl+p 'text:import scope' enter`.
- map-scope-start-confirm: `key del y` (Scope is blank below the buttons) · `key alt+v enter` (card now says `host · not in scope`) · `key a` → `Start the target scope?`.
- map-creds: `key alt+v down down enter` → `! Keychain unavailable · no D-Bus session bus`; `a` → toast.
- map-peek (80x24): `key ctrl+g m down v`.

Findings: `key ctrl+g f` · `key n` (title in edit) · `key 'text:XSS' enter` → `New findingXSS` · `key down enter` (status menu) · `key esc down down enter` (CVSS pickers) · `key esc shift+tab shift+f10` (list menu, no empty block now) · `key esc shift+f6` (header menu `# / Sort by …`) · `key esc shift+f10 end up enter` (export) · `key esc shift+f10 end enter` (import) · `key esc del` (`Delete F-1?`).
Evidence: from Traffic `key alt+f alt+f alt+F` (list focused) · `key tab` · `key m` → `Merge evidence into F-1?`. Viewer: `key esc end enter`. Evidence remove `key shift+tab del`. Third finding: `key esc esc ctrl+g t alt+f alt+F` (this time Detail focused) · `key tab` went into the Description editor; `key shift+tab shift+f10` → detail menu offers only `Merge evidence into F-2… m` though F-3 has two duplicate notices.

Signals: `key ctrl+g s`. Oracle: palette `Start a new Oracle client` → toast `! Oracle off · turn it on in Settings › Oracle`. Canary: `key alt+v down enter` · `key n` · `key 'text:tok1' enter` (token copied automatically, toast) · `key f2` (`Rename canary: tok1_`) · `key esc del` · `key esc shift+f10`. Hit: `key esc ctrl+g t ctrl+r alt+R` · `key ctrl+home right×14 'text:cnry_…'` · `key ctrl+space` · `key alt+M` (`Hits (2)`) · `key tab tab down`.

Jobs: `key ctrl+g j`; `n` → toast `External tools are unavailable in the example project`. Run form: `start --no-example` · `key enter` · `key esc` · `key ctrl+g j` · `key n`. Scans: `key alt+v down enter`. Scan: `key ctrl+g t ctrl+r alt+R f9` · `key tab enter` (dropdown now leads with `Saved Casts`; checks are a submenu) · `key down×8 right` · `key down×7 enter` (Reflected input: unencoded…) · `key esc` (still INSERTION until then) · `key alt+S` · `key shift+f10` (task menu, titled `#1 · Reflected input…`) · `key esc R` (rerun form) · `key esc tab down` (issue detail). Browser: `key ctrl+p 'text:browser' down down down enter` (reset confirm); `Open HEXE's browser…` → `! HEXE's browser cannot start · see Tools`.

Dashboard: Go to menu has no Dashboard row. Palette shows `l in Space menu`; `key space l`.

Extensions: `key ctrl+g x` · `key l` (3 plugins) · `key shift+f10`. Plugin tab: `key esc ctrl+g right down×6 enter`; `key shift+f10` → actions all `select a host`. Row menu: `curl -x http://127.0.0.1:<proxy> http://127.0.0.1:9004/` (proxy port from Dashboard event log, demo port from a Traffic Host header) → 200, `1 host, 1 request`; Go to › Hosts seen; `key shift+f10` → `Note this host n / Send to Recast s / Record as a finding / Copy row text Ctrl+C`.

80x24 pass: replayed Map (tree, peek, node menu, URLs, scope, rule form, creds, path card, param card), Findings (list, detail, viewer), Signals (oracle off, canary new), Jobs (tools, scans), Dashboard, Extensions (load), plugin tab. All reachable with the same keys.

### 3. Friction log

**F-KB-01** `hidden-affordance`: the Map surface and Scope status lines still do not list `M-V views`; it shows on Credentials, Canaries, Scan tasks, Signals, and on the Map only while the filter is open. The Map/Findings view menus have no letters or keys (Signals/Jobs ones show `Alt+Shift+…`).
```
 3 |     ▼┃▸ ✓ surface ┃
 4 |      ┃    scope 1 ┃
 5 |      ┃    creds   ┃
39 | 127.0.0.1 │ Intercept off    Enter open · F8 mode · a include · e exclude · r run · ^G go to · ^P palette · Space menu
```

**F-KB-02** `hidden-affordance`: at 120x40 the Map context line has no `/ filter…` (it is there at 80x24); `/` works.
```
 0 | Map ▾ surface  scope 1  creds      in scope hide:404  1 │ 127.0.0.1
```

**F-KB-03** `inconsistent-binding`: `r run` opens a different menu than Shift+F10: no pivots, cursor on `Include in scope`, Run is the 4th selectable row.
```
 7 |       ▼ /api/v1                        ┃▸ Include in scope                  a ┃
12 |             1  GET                     ┃  Run                               ▸ ┃
```

**F-KB-04** `hidden-affordance`: Space menu context rows still have no letter (`scan with nmap…`, `import scan…`, `views…`, `modes…`, `variables…`, `hooks…`). Go to › Plugins › `◇ Hosts seen` has no letter (→ then ↓×6).

**F-KB-05** `hidden-affordance`: Scope view: toolbar `+ Include … Import… Export…` cannot be reached by Tab; `i` does nothing; import only via palette. `Del` remove is not in the status hints.

**F-KB-06** `dead-end`: Scope with 0 rules is blank below the buttons, no hint (unchanged).

**F-KB-07** `hidden-affordance`: path card cookie rows say `click reveals`; no key is named for revealing by keyboard. The same card's preview shows the cookie in clear (`Cookie: sid=demo-0001`).
```
13 |  sid    ••• (9)  in 16 requests on this host  click reveals
15 | Cookie: sid=demo-0001; prefs=eyJ0aGVtZSI6ImxpZ2h0In0=
```

**F-KB-08** `focus-unclear`: Findings status menu opens 7 rows below the Status row (unchanged); new finding title appends typed text (`New findingXSS`, unchanged).

**F-KB-09** `focus-unclear`: after `Alt+Shift+F`, focus lands on the list one time and on Detail another (unchanged); from Detail, Tab goes into the Description editor, so Shift+F10 then shows an editor menu (Copy/Select all) instead of the finding menu.

**F-KB-10** `hidden-affordance`: with two `Possible duplicate` notices the detail menu only offers `Merge evidence into F-2… m`; F-1 needs moving to the second Notice row (unchanged). Detail/node/editor menus still show 2–3 blank rows after the pivot section.
```
11 |                                                            │ ┃                                   ┃
12 |                                                            │ ┃                                   ┃
```

**F-KB-11** `focus-unclear`: CVSS pickers show no cue for which metric row has focus (no reverse/bold/marker on AV…E rows).

**F-KB-12** `hidden-affordance`: canary new/rename is a bare bottom line with no Enter/Esc hint and an empty status line; F2 not in status hints (unchanged). Canary list, Hits and Issues selection are colour-only (`bg=#444444`, no `▸`) (unchanged).

**F-KB-13** `dead-end`: toasts outlive their event: `✓ Created F-2 · Alt+Shift+F goes there` stays in Findings; `Loading plugins…` stays after 3 plugins loaded; after picking a check the app stays in INSERTION mode until Esc (unchanged).

**F-KB-14** `layout-break`: 80x24 peek: stray `▀` column at the right of the Map tree (unchanged); peek shows `Facts  Tags  +1`.

**F-KB-15** `layout-break`: 80x24 param card rule has no gap (`‹ GET /api/v1/export › fmt────`); context line shows `creds –` (unchanged).

**F-KB-16** `layout-break`: 80x24 finding detail cuts choices with no ellipsis (`[Draft] Confirmed`); browser reset dialog cuts `…are de…`; `Remove this evidence?` body text touches the frame (`┃Its pinned bytes go too, unless other evidence uses them┃`).

**F-KB-17** `inconsistent-binding`: Dashboard has a lens chip but no Go to row (unchanged). Help still uses `Site map`/`Services`; URLs view button `[ Show in Site map ]`; browser toast says `see Tools`; palette `Settings: Settings: Browser`.

**F-KB-18** `dead-end`: plugin `Hosts seen` ignores the 20 example rows; it fills only from a new proxied request, and the right demo port must be read from Traffic (curl to 9001 gave 403 in a session whose demo was on 9004).

**F-KB-19** `focus-unclear` (colour-only): disabled menu rows are grey text only (unchanged).

### 4. Regressions (compared with `ux-loop/iter-02/parts/nav-report-keyboard.B.md`)

Worse:
- map-scope-import: 3 → 8 actions — same path; iter-02 counted from the Scope view, this run from launch. No real change.
- map-surface-empty discovery: hint → trial, because `/ filter…` is gone from the 120-col Map context line (F-KB-02).
- New: `r run` opens a menu that differs from Shift+F10 with the cursor on `Include in scope` (F-KB-03).
- New: cookie values masked in the card but in clear in its preview; reveal named only as `click` (F-KB-07).
- New: Insertion dropdown puts `Saved Casts` first; checks moved to a `Checks for param.value ▸` submenu (+1 action, ↓×8 to reach it).

Better:
- plugin-row-menu: no → yes (a proxied request now adds a row when sent to the demo's real port).
- map-run-submenu: 11 → 8 actions via the visible `r run` hint.
- Scope view shows `Include (1)` on first render (iter-02 F-KB-03 fixed).
- Removing the last rule now shows `host · not in scope` (iter-02 F-KB-04 fixed).
- Findings list menu has no blank block before the first action (iter-02 F-KB-10 fixed).
- Scan task menu titled `#1 · Reflected input…` instead of `request #21` (iter-02 F-KB-13 fixed).
- Signals and Jobs view menus show the direct keys (`Alt+Shift+M`, `Alt+Shift+S`).


---

## Group C

## Navigation report · keyboard-only · group C · iter-03

Session `kbC3`, keyboard only (no mouse events). Sections: Apprentice, Recast, Ritual, Insertion points and Quick Cast, Transmuter, Comparer.
Start view = Traffic list right after `harness start` (120x40), row 20 preselected. The context line is now row 0 (`Traffic ▾ proxy ▾ / …`).
"Way back" = Traffic list via `ctrl+g t` (2 actions) unless noted. It worked from every surface once overlays were closed with `esc`.
Raw log: `ux-loop/harness/run/kbC3.log`.
Environment: the proxy port was held by a parallel session in the new-project run (`✗ Proxy not started: port in use`). That is the shared machine, not the app. The Apprentice port 8072 was free, so Tier 1 and Tier 2 started this time.

### 1. Summary table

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

### 2. Path per surface (from `harness log`, grouped)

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

### 3. Friction log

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

### 4. Regressions (vs `ux-loop/iter-02/parts/nav-report-keyboard.C.md`)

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
