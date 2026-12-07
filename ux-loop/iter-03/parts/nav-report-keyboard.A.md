# Navigation report: keyboard only, group A (session kbA3), iteration 3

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

## 1. Summary table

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

## 2. Path per surface (harness syntax; each from `harness --session kbA3 start` unless noted)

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

## 3. Friction log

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

## 4. Regressions vs `ux-loop/iter-02/parts/nav-report-keyboard.A.md`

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
