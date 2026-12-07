# Navigation report — mouse only — iter-01

Merged from three testers (groups A/B/C), each a fresh agent on its own harness session. Parts kept in `parts/`.

---

## Group A

## Navigation report: mouse only, group A (session msA, iteration 1)

I used no key events at all. I sent HTTP requests from outside the app (curl through the proxy, and a local `python -m http.server` serving a 1.1 MiB text file and a corrupt PNG) only to set up preconditions: held requests, a truncated body, a failed render.
Action counts are mouse events (click, double-click, drag, scroll) counted from a fresh launch. `+ext` means the path also needs a request from outside the app.
In the "80x24 ok" column, `—` means the surface needs ≥150 columns, and "not tried" means I did not replay it at 80x24.
Note on wide characters: the harness `text` output index equals the screen column, so the click columns below are exact.

### 1. Summary table

| id | reached | actions | discovery | way back (actions) | 80x24 ok |
|---|---|---|---|---|---|
| context-line | yes | 0 | visible | n/a | yes (shows all view words `all proxy sockets` at 80; at 120/160 only the current view word) |
| status-line | yes | 0 | visible | n/a | yes (fewer hints: no `F8 mode`) |
| rail | yes (160 cols) | 0 | visible | n/a | — |
| rail-bench | yes (160 cols) | 0 | visible | n/a | — |
| toast | yes | 4 | trial-and-error | auto (about 3 s) | yes |
| too-small | yes | 1 (resize) | n/a | yes (resize) | n/a |
| lens-default-note | n/a | – | – | – | – (did not appear on a true first run) |
| startup-open-project | yes | 0 | visible | – | yes |
| walkthrough-authorized | yes | 1 | visible | continues | yes |
| terminal-choice | yes | 2 | visible | continues | yes |
| colours-choice | yes | 3 | visible | continues | yes |
| tutorial-question | yes | 4 | visible | continues | yes |
| walkthrough-certificate | yes | 6 | visible | continues | yes |
| walkthrough-proxy | yes | 7 | visible | continues | yes |
| walkthrough-check | yes | 8 | visible | yes, 1 (`[ Done ]`, empty Traffic) | yes |
| command-palette | yes | 1 | visible hint `^P palette` | yes, 1 (click outside) | yes |
| help-overlay | yes | 2 | visible (Space › `? keys`) | yes, 1 (outside, or the `Esc close` hint) | yes (full width; closes only through the `Esc close` status hint) |
| go-menu | yes | 1 | visible hint `^G go to` | yes, 1 | yes |
| mode-menu | yes (≥100 cols) | 1 | visible hint `F8 mode` | yes, 1 | **no hint at 80x24**; reachable only from the palette (about 30 wheel notches) |
| space-menu | yes | 1 | visible hint `Space menu` / `M-; menu` | yes, 1 | yes |
| space-menu-act-marked | yes | 5 | visible hints | yes, 2 (outside, then the `Esc leave` hint) | not tried (no F8 at 80) |
| go-to-id-prompt | yes (text-input-required to use) | 2 | Space menu | yes, 1 (click list) | not tried |
| quit-dialog | yes | 2 | Space › quit | yes, 1 (`[ Cancel ]`) | not tried |
| context-menu-editor | yes | 2 (double-click row, right-click editor) | trial-and-error | yes, 1 | yes |
| context-menu-convert-sub | yes (only in an editable editor) | 6 +ext (Go, Held, intercept on, drag, right-click, Convert) | trial-and-error | yes, 1 | not tried |
| pivot-menu-section | yes | 1 (right-click row) | trial-and-error | yes, 1 | not tried |
| pivot-popup | yes | 1 | trial-and-error | yes, 1 | not tried |
| copy-as-menu | yes | 3 (click row, Space, `copy as…`) | Space menu | yes, 1 | not tried |
| recipe-apply-menu | yes | 5 | context menu › Selection ▸ | yes, 1 | not tried |
| recipe-preview | yes | 6 | as above | yes, 1 (`[ Close ]`) | not tried |
| pipe-to-shell-prompt | yes (text-input-required) | 5 | context menu › Selection ▸ | yes, 1 | not tried |
| variables-view | yes | 2 | Space menu | yes, 1 (`[ Close ]`) | not tried |
| set-variable-prompt | yes (text-input-required) | 5 | context menu › Selection ▸ | yes, 1 | not tried |
| hooks-menu | yes | 2 | Space menu | yes, 1 | not tried |
| entity-tags-dialog | yes (text-input-required to add a tag) | 3 (Map, right-click host, `Tags…`) | trial-and-error | yes, 1 (`[ Done ]`) | not tried |
| entity-note-dialog | yes (text-input-required) | 3 | trial-and-error | yes, 1 (`[ Cancel ]`) | not tried |
| scry-side-by-side | yes | about 24 (palette scroll; see path) | palette only | yes, 1 (click the thin strip outside) | not tried |
| scry-unified | yes | about 25 | palette only, then a visible toggle | yes, 1 | not tried |
| scry-identical | yes | about 26 | palette only | yes, 1 | not tried |
| project-picker-open | yes | about 25–30 (palette scroll) | palette only | yes, 1 | not tried |
| project-picker-new | yes (text-input-required) | about 26 (palette scroll) | palette only | yes, 1 | not tried |
| project-save-as | partial | about 85 palette scroll notches + 2 | palette only | yes, 1 | not tried |
| project-switch-confirm | no (text-input-required) | – | – | – | – |
| close-example-confirm | yes | 2 (`^G`, `y Close example project`) | Go menu | yes, 1 (`[ Cancel ]`) | not tried |
| traffic-lens | yes | 0 | visible | – | yes |
| traffic-proxy-list | yes | 0 | visible | – | yes |
| traffic-all-list | yes | 2 (click the `proxy` word, then `all`) | trial-and-error | yes, 2 | yes |
| traffic-sockets-list | partial (empty state only) | 2 | trial-and-error | yes, 1 (click `proxy`) | not tried |
| traffic-socket-message | n/a | – | there is no WebSocket traffic in the example | – | – |
| traffic-filter-field | yes (text-input-required to use) | 1 | visible `/ filter…` | yes, 1 (click list) | not tried |
| traffic-chip-filters | partial | 1 | visible chip | yes, 1 (`clear` chip) | yes (2xx/3xx/4xx/5xx show only at 80) |
| traffic-body-search | yes (text-input-required) | 2 | Space › `; search bodies` | yes, 1 | not tried |
| traffic-peek | yes (80 cols) | 2 (click row, `v peek` hint) | visible hint | yes, 1 (`v close peek`) | yes |
| traffic-exchange-preview | yes (≥100 cols) | 1 | visible | – | n/a |
| traffic-exchange-open | yes | 1 (double-click) | guessed | partial: only the `Esc back` hint works, and it is not always shown | yes |
| traffic-row-menu | yes | 1 (right-click row) | guessed | yes, 1 | not tried |
| traffic-header-menu | yes | 1 (right-click the `Status` header) | trial-and-error | yes, 1 | not tried |
| traffic-crumb-menu | yes | 1 (click the host crumb) | trial-and-error | yes, 1 | not tried |
| traffic-delete-confirm | yes | 2 (sometimes 3) | context menu | yes, 1 (`[ Cancel ]`) | not tried |
| traffic-comment-edit | yes (text-input-required) | 2 | context menu | yes, 1 (click list) | not tried |
| traffic-mark-rows | yes (≥100 cols) | 2 (`F8 mode`, `Mark rows`); clicking rows marks them | visible hint | yes, 1 (`Esc leave` hint) | no `F8` hint; palette only |
| logger-clear-confirm | yes | 4–5 (view › all, right-click, `Clear the log…` clicked twice) | context menu | yes, 1 (`[ Cancel ]`) | not tried |
| logger-paused | partial (only the `paused` chip; `N left out`/`resume` need new traffic) | 4 | context menu | yes (context menu `Resume logging`) | not tried |
| held-lens | yes | 1 (rail at 160) / 2 (Go menu) | visible | yes, 1 (rail Traffic) | yes |
| held-off | yes | 1–2 | visible | yes | yes |
| held-waiting | yes | 2–3 (`[ Intercept is off ]` button) | visible button | yes | yes |
| held-request | yes | 3 +ext | visible | yes (`[ Forward ]`) | yes |
| held-response | yes | 5 +ext (`[ Responses off ]`, `[ Forward ]`) | visible button | yes (`[ Forward ]`) | not tried |
| held-ws-message | n/a | – | there is no WebSocket in the example | – | – |
| held-editor-menu | yes | 4 +ext (right-click editor) | guessed | yes, 1 | yes (`▾ 3 more`, scrolls) |
| held-leave-confirm | no | – | 3 strategies failed (see F-MA-09) | – | – |
| message-editor | yes | 2 (double-click row, click editor) | guessed | `Esc back` hint | yes |
| message-brief | yes | 2 (double-click, `brief`) | visible tab word | yes, 1 (`raw`) | not tried |
| message-raw | yes | 1 (the default in an opened exchange) | visible | – | yes |
| message-hex | yes | 2 | visible tab word | yes, 1 | not tried |
| message-render | yes | 2 | visible tab word | yes, 1 | not tried |
| render-states | yes (`⚠ Image failed`) | 3 +ext (served a corrupt PNG) | visible | yes | not tried |
| message-truncated | yes | 3 +ext (1.1 MiB body; the text shows in the status line only when the response pane is focused) | visible `!` on the rule | yes | not tried |
| settings | yes | 2 (`^G`, Settings) | Go menu | yes (Go › Traffic) | yes |
| settings-section | yes | 3 | visible list | – | yes (the list scrolls; Project/Files are below the fold) |
| settings-readonly-sections | yes | 2 | visible | – | yes |
| settings-problems | n/a | – | a fresh config has no problems; the `•1`/`•2` marks are unexplained | – | – |
| settings-keymap | yes | 3 | visible | – | not tried |
| settings-wordlists | yes (text-input-required to add) | 3 | visible | – | not tried |
| settings-apprentice | yes | 3 | visible | – | not tried |
| settings-guard | yes | 4–5 | trial-and-error (only `[x]` toggles) | yes, 1 (`[ Cancel ]`) | not tried |
| settings-api-key-remove | no (text-input-required: a key must be typed first) | – | – | – | – |
| settings-secret | no (text-input-required) | – | – | – | – |
| tutorial-forget-confirm | yes | 5 (`^G`, Settings, Tutorial, `[ Reset tutorial progress ]` ×2) | visible button | yes, 1 (`[ Cancel ]`) | not tried |
| tutorial-map | yes | 5 (`^G`, Start tutorial, `Esc leave`, `^G`, Start tutorial) | trial-and-error | yes, 1 (`[ Close ]`) | not tried |
| tutorial-callout | yes | 2 (`^G`, `k Start the tutorial`) | Go menu | yes, 1 (`Esc leave` hint) | yes |
| tutorial-strip | partial | 3 (callout, then resize to 64x18) | n/a | resize | the strip shows only `… [ Show me ] [ Take me back ] …`; the step text is gone |
| tutorial-not-yet | no | – | Do steps have no `[ Next ]`; I never saw a "not done yet" message | – | – |
| tutorial-last | no | – | over budget (8 chapters) | – | – |
| practice-tasks | yes | 2 (`^G`, `b Practice tasks`) | Go menu | yes, 1 (`[ Close ]`) | not tried |
| first-visit-tour | no | – | Full mode set; Transmuter, Findings and Recast visited; none appeared | – | – |
| live-tip | no | – | tips mode in a temporary project; Held and Recast visited; none appeared | – | – |
| example-restart-confirm | yes (non-example project only) | 5 (`^G`, Settings, Tutorial, `[ Open example project ]` ×2) | visible button | yes, 1 (`[ Cancel ]`) | not tried |

Counts: **yes 81, partial 7, no 9, n/a 6** (103 ids). The no rows: held-leave-confirm, project-switch-confirm, settings-api-key-remove, settings-secret, tutorial-not-yet, tutorial-last, first-visit-tour, live-tip. The last no is example-restart-confirm *inside the example project*, which only says "This is the example project"; I counted the surface as yes because it is reachable from a temporary project.

### 2. Paths per surface (from `harness log`, coordinates at 120x40 unless noted)

- **space-menu**: `click 112 39` (the `Space menu` hint). Close: `click 30 10` (outside).
- **go-menu**: `click 44 39` (`^G go to`). **mode-menu**: `click 54 39` (`F8 mode`). **command-palette**: `click 104 39` (`^P`). All close with a click outside.
  I first thought these hints were only partly clickable. That was my own mistake: I measured the columns in bytes, not characters. The whole hint is clickable.
- **help-overlay**: `click 112 39`, then `click 84 36` (`? keys`). Close: `click 3 30`.
- **quit-dialog**: Space, then `click 82 37` (quit). Back: `click 61 22` (`[ Cancel ]`).
- **rail/rail-bench** (160x40): visible right after `start`. **held-lens**: `click 4 3` (rail Held).
- **held-waiting**: `click 122 1` (`[ Intercept is off ]`). **held-request**: `curl -x proxy …` from outside. **held-editor-menu**: `click 30 5 right`.
- **held-response**: `click 146 1` (`[ Responses off ]`), then `click 22 1` (`[ Forward ]`).
- **held-leave-confirm**: with 1 pending I tried `click 4 2` (rail Traffic), Go menu › Traffic, and rail Map. Each time I left with no confirm.
- **traffic-all-list / sockets**: `click 20 0` (the word `proxy` opens a hidden view menu), then `click 23 3` (all) or `click 23 5` (sockets).
- **traffic-row-menu / pivot-popup / pivot-menu-section**: `click 30 5 right`. The title is `Pivot · request #4`. Headers are Related/Enrich (Send at wider anchor).
- **logger-paused**: in the row menu, `click 30 22` (Pause logging). **logger-clear-confirm**: in the row menu, `click 30 23`. The first click answered `The menu changed · click the row again`; the second click opened `┏ Clear the log?`.
- **traffic-filter-field**: `click 46 0`. **traffic-chip-filters**: `click 56 0` (static); after that `19 of 21`, and `scope` was replaced by `clear`.
- **traffic-body-search**: Space (`click 158 39`), then `click 60 31`. **go-to-id-prompt**: Space, then `click 56 33`.
- **traffic-mark-rows / space-menu-act-marked** (160 cols): `click 64 39` (`F8`), `click 60 15` (Mark rows), `click 30 5`, `click 30 7` (`+` marks), then `click 143 39` (`M-; menu`): `Act on 2 marked`. Leave: `click 158 39` (`Esc leave`).
- **traffic-delete-confirm**: `click 30 9 right`, wait, then `click 33 23`. My first try at col 20 was outside the menu. **traffic-comment-edit**: the same menu, `Comment…`.
- **traffic-header-menu**: `click 61 1 right` (Status header). On `# / Method` (`click 30 1 right`) I got the row menu instead.
- **traffic-crumb-menu**: `click 32 0` (host crumb), which shows `Show column Host` and `Copy 127.0.0.1:9003`.
- **traffic-exchange-open**: `click 40 7 --double`. **message-brief**: `click 72 1`. **message-hex**: `click 84 1`. **message-render**: `click 152 1`. Clicking `HTML text ▸` cycles text → source → decoded.
- **context-menu-editor**: `drag 25 3 34 3`, then `click 30 3 right`. The Selection ▸ submenu (`click 35 10`) contains Pipe to shell…, Transmute with recipe…, and Set variable….
- **recipe-apply-menu / recipe-preview**: Selection ▸ `click 76 11`, then `click 40 5` (url-encode). This gives `┏ Recipe url-encode · 9 B → 13 B`.
- **copy-as-menu**: Space, then `click 30 37`. **variables-view**: Space, then `click 82 34`. **hooks-menu**: Space, then `click 82 35`.
- **toast**: in variables-view, `click 72 24` (`[ Reload ]`). The status line then shows `Variables reloaded`.
- **close-example-confirm**: `click 72 39` (`^G`), then `click 60 21`.
- **project-picker-open / new / save-as**: `^P`, then about 20–85 wheel notches until the row shows. The first click selects and re-centres the list; a second click runs the row. In the example, Save-as says `Save project as is unavailable in the example project`. In a temporary project it opens the `Save project as` picker, not the `Save project as?` modal.
- **scry**: select row 6, `^P`, about 18 wheel notches to `Comparer: Mark response as A (Scry)`, then 2 clicks. Then I needed `Esc back`, because rail › Traffic does not leave the open exchange. Select row 7, then `click 26 39` (`^F12 compare` hint): `┏ Scry · A … ↔ B …`. `click 61 4` gives Unified. For identical: A = #10, B = #18, which gives `Identical responses`.
- **entity-tags/note**: rail Map, `click 30 2 right` (host), `Tags…` or `Note…`.
- **settings**: `^G`, then `click 83 14`. Sections: `click 22 <row>`. **settings-guard**: Proxy, then click `[x]` at col 71 of the `Verify upstream TLS` row. Clicking the label did nothing.
- **tutorial-forget-confirm**: Tutorial section, then `[ Reset tutorial progress ]`. The first click only focused the pane.
- **tutorial-callout**: `^G`, then `k Start the tutorial`. I stepped with clicks only. Press steps can be done with the mouse by clicking the hint the step names (`? help`, `v peek`, `Ctrl+G go to`). For "Press m" (Map) I clicked Map in the Go menu.
- **tutorial-map**: `Esc leave` hint, then Go › Start the tutorial again: `┏ Tutorial … leads found 0 of 3`.
- **first run** (`--first-run --no-example`): `click 30 5` (Temporary project), `click 90 31` (I understand), `click 25 29` (Use this), `click 25 26` (Use this), `click 35 18` (Live tips only), `click 30 23` (Start), `click 92 31` (Next ▸) ×2, `click 94 31` (Done). At 80x24 the same path works with every dialog full width.
- **render-states**: a curl through the proxy fetched a corrupt `bad.png`, then I opened it in Traffic: `⚠ Image failed: image is corrupt…`. **message-truncated**: a 1.1 MiB body: rule `Response !`; focusing the response pane gives `Showing first 256 KiB of 1.1 MiB`.
- **too-small**: `resize 50 14`.

### 3. Friction log

- **F-MA-01** `hidden-affordance`. The view word in the context line (`proxy`) is a clickable menu, but nothing marks it. At 120/160 only the current view word shows, so `all`/`sockets` cannot be found by looking.
  `0 | Traffic  proxy · 127.0.0.1:9005  / filter…   static  20 │`
  I expected visible view words, as at 80x24 (`Traffic  all  proxy  sockets`). There are none.
- **F-MA-02** `dead-end`. In an opened exchange, clicking rail `Traffic` or Go menu › Traffic does not return to the list. The only way back is the `Esc back` status hint, and that hint disappears when the response pane is focused.
  `39 | 2/3 │ Intercept off  ^R recast · ^G go to · F8 mode · M-R raw · M-N/F6 renderer · ^T intercept · ^P palette · M-; menu`
- **F-MA-03** `no-mouse-path` (80x24). The status line has no `F8 mode` hint, and the Space menu has no Mode or Mark rows row. Mode menu and Mark rows are reachable only by scrolling the palette for about 30 notches.
  `23 | 0/20 │ Intercept off  Enter open · ^G go to · v peek · ^P palette · Space menu`
- **F-MA-04** `inconsistent-binding`. Right-clicking the list header gives a column menu on `Status`, but the row menu on `#`/`Method`. The column menu is titled `┏ Pivot · request #11` and offers "Sort by URL", although I right-clicked Status.
- **F-MA-05** `mouse-target-too-small` / `dead-end`. Context menus grow after they open (the pivot rows load asynchronously).
  The first click on a row answers `The menu changed · click the row again`, or hits a different row. One click on `Delete…` closed the menu and did nothing.
- **F-MA-06** `hidden-affordance`. Scry (Mark response as A, Compare with A) appears in no context menu or Space menu, only in the palette.
  The palette needs text to filter, so a mouse user scrolls about 18–85 notches. A click on a palette row first re-centres the list (the row jumps), and only a second click runs it.
- **F-MA-07** `layout-break`. The Space band and the prompt bands (Pipe to shell, Set variable, Go to id) are only about 104 columns wide at 120/160. The pane underneath shows through on the right, and stray characters appear after `bench`.
  `30 |▸ Traffic   20  recast   / filter   bench   0  ry`
- **F-MA-08** `focus-unclear`. These states are shown by colour only: chip on/off (`static`, `scope`), Scry `Side by side`/`Unified`, the walkthrough platform tabs `[Firefox] [Chrome (Linux)] …`, the accent swatches `█ Default █ Ember …`, and the Space/Go menu "bright letters". The chip row also changes its own set when toggled: `scope` vanishes and `clear` appears.
- **F-MA-09** `dead-end`. Leaving Held with 1 pending request never asks (I tried rail Traffic, Go › Traffic and rail Map). The request stays pending silently.
  `39 | Traffic › 0/20 │ Intercept on · 1 pending  Enter open …`
- **F-MA-10** `dead-end`. `Copy URL` and `Copy as…` give no visible feedback: no toast, even with a 50 ms settle.
- **F-MA-11** `no-mouse-path` (temporary). A toast replaces all status-line hints for about 3 s. During that time the mouse user's only navigation targets (`^G go to`, `Space menu`) are gone.
  `39 | Held │ Intercept off      Forwarded GET 127.0.0.1:9000/`
- **F-MA-12** `hidden-affordance`. In Settings, clicking a checkbox row's label does not toggle it; only a click on `[x]` does. The first click on a field or button only moves focus into the pane, so every button needs 2 clicks.
- **F-MA-13** `dead-end`. `Save project as…` is unavailable in the example project. Neither quit dialog (example or temporary) offers to save, so `┏ Save project as?` never appeared.
- **F-MA-14** `focus-unclear`. The tutorial says "Each name has one bright letter. Press m." The bright letter is not visible without colour or underline. Clicking Map in the Go menu satisfies the step, but the text never says a click works.
- **F-MA-15** `layout-break`. At 64x18 during the tutorial, the callout collapses to one line, `16 | … [ Show me ]  [ Take me back ]   [ Next ]  [ Back ]  [ Skip ]`. The step text is replaced by `…`, and there is no chapter or leads counter.
- **F-MA-16** `dead-end`. Tutorial map › `[ Start over ]` restarts at "These are the 20 requests HEXE saw" while an exchange is still open (no list visible). Only a new `[ Take me back ]` button hints at the mismatch.
- **F-MA-17** `hidden-affordance`. Live tips and first-visit tours never appeared, in either `tips` or `full` mode (Settings › Tutorial shows `shown 0 of 3` for every tip).
- **F-MA-18** `no-mouse-path` (temporary). For the first 1–3 s after start, the status line reads only `Recording the example session…`, with no clickable hints.
- **F-MA-19** `inconsistent-binding`. The tutorial question has one `[ Start ]` button for all three choices, including "Live tips only" and "No tutorial".
- **F-MA-20** naming (no matching tag). Classic tool names appear in lens screens:
  - `Select one in Logger` (Traffic › all)
  - `Every request logged so far leaves the Logger`
  - `Requests show up in Proxy › HTTP history. Set the scope in Target` (walkthrough 4 of 4)
- **F-MA-21** `inconsistent-binding`. The body-search field placeholder reads `/ bodies: url, host or header text`, the same as the plain filter.
- **F-MA-22** `layout-break`. The quit dialog at 120 cols cuts a line short: `The example's own proxy on 127.0.0.1:35795 will stop (t…`.
- **F-MA-23** `inconsistent-binding`. In the sockets view, clicking `proxy` switches straight to proxy. In the proxy view, the same word opens a menu.
- **F-MA-24** `focus-unclear`. At 160 cols the Held context line shows no lens name (`◆ example :9003 │ proxy 127.0.0.1:37327 … 0 pending`); only the rail says Held.

Positive note: the palette lists `Navigation: Cancel or close  Esc`. Combined with clicks outside and the `Esc …` status hints, every overlay I opened could be closed by mouse. No modal trapped me.


---

## Group B

## Nav report: mouse-only, group B (session msB, iteration 1)

Sections: Map lens (Target), Findings lens, Signals lens (Oracle, Canary), Jobs lens (tools + scans), Dashboard, Extensions and plugin tabs.
Default size 120x40, 80x24 pass afterwards. No key events were sent. Tools on PATH: only `chromium` (no nmap/ffuf/nxc/sslscan/subfinder). No D-Bus session, so no keychain.

Notation: `L` = click the lens name at col 2 row 0 (opens the ` Go to ` list). `Go X` = click that row. Counts are actions from a fresh launch (Traffic list).
Way back is the same for every surface unless noted: `L` + `Go to Traffic` (2 clicks; works from every lens and from the plugin tab). Dialogs close with their `[ Cancel ]`/`[ Close ]` button. Menus close when you click outside them.

### 1. Summary table

| id | reached | actions | discovery | way back | 80x24 ok |
|---|---|---|---|---|---|
| map-lens | yes | 2 | trial-and-error (lens name does not look clickable) | yes, 2 | yes |
| map-surface-tree | yes | 2 | trial-and-error | yes, 2 | yes |
| map-surface-empty | no | 6 tried | trial-and-error; filter needs text | n/a | n/a (`text-input-required`) |
| map-card-host | yes | 2 | visible | yes, 2 | n/a (no card <100 cols, peek instead) |
| map-card-service | yes | 3 | visible | yes, 2 | yes (as peek, 4) |
| map-card-path | yes | 3 | visible | yes, 2 | yes (as peek, 4) |
| map-card-param | yes | 5 | trial-and-error (double-click on a card row) | yes, 2 | **no** (peek rows don't open) |
| map-peek | yes (80x24 only) | 4 | visible hint `v peek` | yes, 2 | yes |
| map-urls | yes | 4 | trial-and-error (clicked `1 found` in card) | yes, 3 (`surface` word, then L + Go) | yes, via right-click → Show discovered URLs (6; needed 2 clicks, see F-MB-07) |
| map-node-menu | yes | 3 | guessed (right-click) | yes | yes |
| map-run-submenu | yes | 4 | visible (`Run ▸`) | yes | yes |
| map-run-confirm | n/a | – | no tool installed | – | – |
| map-run-info | yes | 5 | visible | yes, `[ Close ]` + 2 | yes |
| map-wordlist-picker | n/a | – | ffuf not installed | – | – |
| map-edit-command | n/a | – | no tool installed | – | – |
| map-scan-nmap | yes | 5 | hidden: Space menu hint → palette → `Target: Scan with nmap…` | yes, `[ Cancel ]` | not tried |
| map-rescan-menu | n/a | – | no host scanned before | – | – |
| map-run-on-shown | n/a | – | needs a tool and a typed filter | – | – |
| map-origins-dialog | n/a | – | the example has one origin | – | – |
| map-import-scan | yes | 5 | hidden: Space menu → palette → `Target: Import scan…` | yes, `[ Cancel ]` | not tried |
| map-also-scope | n/a | – | no tool installed | – | – |
| map-out-of-scope-confirm | n/a | – | no tool installed | – | – |
| map-cred-picker | n/a | – | nxc not installed, no keychain | – | – |
| map-session-ffuf | n/a | – | ffuf not installed | – | – |
| map-scope | yes | 3 | visible (`scope` word on the context line) | yes, 2 | yes |
| map-scope-rule-form | yes | 4 | visible (`Edit`, `+ Include`, `+ Exclude`) | yes, `[ Cancel ]` | yes |
| map-scope-import | yes | 4 | visible (`Import…`) | yes, `[ Cancel ]`; you have to type the path (`text-input-required`) | yes |
| map-scope-remove-confirm | yes | 4 | visible (`Remove`) | yes, `[ Cancel ]` | yes |
| map-scope-start-confirm | yes | 8 | trial-and-error | yes | not tried |
| map-creds | yes | 3 | visible (`creds`) | yes, 2 | yes |
| map-cred-form | n/a | – | no keychain (`+ Add` toasts the reason) | – | – |
| map-cred-delete | n/a | – | no keychain, no credential | – | – |
| findings-lens | yes | 2 | trial-and-error (lens name) | yes, 2 | yes |
| findings-list | yes | 4 | visible (empty state says right-click a request) | yes, 2 | yes |
| findings-detail | yes | 4 | visible | yes, 2 | partial (value rows cut off, F-MB-21) |
| findings-viewer | yes | 5 | visible (`Evidence` row) | yes, 2 | yes, after scrolling the detail (6) |
| findings-cvss-edit | yes | 5 | trial-and-error (double-click) | yes, 2 | not tried |
| findings-status-menu | yes | 6 | trial-and-error (single click only selects the row) | yes, click outside | not tried |
| findings-duplicates-menu | partial | 12 | trial-and-error | yes | not tried |
| findings-list-menu | yes | 5 | guessed (right-click) | yes | not tried |
| findings-header-menu | yes | 5 | guessed (right-click on the header) | yes | not tried |
| findings-export | yes | 6 | visible (list menu row) | yes, `[ Cancel ]` | not tried |
| findings-import | yes | 6 | visible (list menu row) | yes, `[ Cancel ]`; you have to type the path | not tried |
| findings-delete-confirm | yes | 6 | visible (list menu row) | yes, `[ Cancel ]` | not tried |
| findings-evidence-remove | yes | 7 | guessed (right-click the Evidence row) | yes, `[ Cancel ]` | not tried |
| signals-lens | yes | 2 | trial-and-error (lens name) | yes, 2 | yes |
| oracle-off | yes | 2 | visible | yes, 2 | yes |
| oracle-consent | **no** | 9 tried | – | – | – (`no-mouse-path`) |
| oracle-new-client-confirm | n/a | – | Oracle can't be on (needs config, restart and network) | – | – |
| oracle-interactions | n/a | – | same | – | – |
| oracle-interaction-detail | n/a | – | same | – | – |
| oracle-payloads-field | n/a | – | same | – | – |
| oracle-row-menu | n/a | – | same | – | – |
| canary-workbench | yes | 3 | visible (`canary`) | yes, 2 | yes |
| canary-new | partial | 5 | guessed (right-click the list) | yes, clicking elsewhere cancels it silently | not tried (`text-input-required` to finish) |
| canary-rename | no | – | needs a canary, and making one needs typed text | – | `text-input-required` |
| canary-delete | no | – | same | – | `text-input-required` |
| canary-hit-detail | no | – | needs a canary and a hit | – | `text-input-required` |
| canary-menu | yes | 4 | guessed (right-click) | yes | not tried |
| jobs-lens | yes | 2 | trial-and-error (lens name) | yes, 2 | yes |
| jobs-tools | yes | 2 | visible | yes, 2 | yes |
| jobs-results | n/a | – | no finished job (no tools; the example blocks tools) | – | – |
| jobs-run-form | yes (non-example project only) | 5 from `--no-example` | visible (`+ Run a tool` on the rule) | yes, `[ Cancel ]` | not tried |
| jobs-run-confirm | n/a | – | no tool installed | – | – |
| jobs-cancel-confirm | n/a | – | no job can run | – | – |
| browser-confirm | **no** | 6 tried | chromium is installed, but no mouse entry point found | – | – |
| browser-strip | no | – | depends on browser-confirm | – | – |
| browser-refused-hosts | no | – | same | – | – |
| browser-reset-confirm | no | – | no entry point found | – | – |
| scans-tasks | yes | 3 (empty) / 10 (with a task) | empty state says `Reveal points: F9` (key only); the `F9 points` status hint is clickable | yes, 2 | yes |
| scans-issue-detail | yes | 11 | visible | yes, 2 | yes |
| scans-task-menu | yes | 11 | guessed (right-click) | yes | yes |
| scans-rerun-form | yes | 12 | visible (task menu row) | yes, `[ Cancel ]` | yes |
| scans-cancel-confirm | no | – | the 4-request scan finishes before it can be cancelled | – | – |
| dashboard | yes | 2 | visible (Go-to menu row) | yes, 2 | yes |
| extensions | yes | 2 | visible (Go-to menu row) | yes, 2 | yes |
| extensions-row-menu | yes | 5 | guessed (right-click; plugins first loaded with right-click → Load plugins) | yes | not tried |
| extensions-operations | yes | 4 | visible (Details `ops ◇ plugin.hexe.demo.rot-n`) | yes, 2 | yes |
| plugin-tab | yes | 6 | visible (`◇ Hosts seen` at the end of the Go-to menu) | yes, 2 | yes |
| plugin-actions-menu | yes | 7 | visible (`[ ⋯ ]` on the context line) | yes | not tried |
| plugin-row-menu | no | – | the pane has 0 rows: the plugin loads after the example traffic, and the mouse can't make new proxy traffic | – | – |

Counts (81 ids): **yes 48** · **partial 2** (findings-duplicates-menu, canary-new) · **no 11** · **n/a 20**. map-peek counts as yes because it exists only below 100 cols. jobs-run-form counts as yes: reached in a non-example project.

### 2. Path per surface

Taken from `harness log` (session msB). Coordinates are col,row.

- **map-lens / map-surface-tree / map-card-host**: `click 2 0` (lens name → Go-to list) · `click 10 5` (Go to Map). First I clicked the lens name to see whether it was a button. It was the only mouse entry I found: at 120 cols there is no rail and no tab bar.
- **map-card-service**: … · `click 15 3` (service row).
- **map-card-path**: … · `click 20 5` (`/account` row).
- **map-card-param**: … · `click 25 9` (export row; clicking the `?fmt` text only selected the endpoint) · `click 70 10` (card Params row: this only selects it) · `click 70 10 --double` → `‹ GET /api/v1/export › fmt   param`.
- **map-node-menu**: … · `click 15 3 right` → `┏ Pivot · 127.0.0.1:9000`.
- **map-run-submenu**: … · `click 20 12` (Run) → ffuf rows `not installed`.
- **map-run-info**: … · `click 60 12` → `┏ ffuf is not installed`, closed with `click 69 23` `[ Close ]`.
- **map-urls**: L · Go Map · `click 15 3` · `click 70 12` (`1 found · 1 answered 2xx` in the card) → `━ ▸ Map › 127.0.0.1:9000 › URLs`. Back: `click 7 0` (`surface`).
- **map-scope**: L · Go Map · `click 15 0` (`scope 1`).
- **map-scope-rule-form**: … · `click 23 2` (`Edit`) → `┏ Edit include rule`. My first click at col 20 landed between `+ Exclude` and `Edit` and opened `Add exclude rule`.
- **map-scope-remove-confirm**: … · `click 29 2` → `Remove scope rule?`.
- **map-scope-import**: … · `click 38 2` → `┏ Import scope rules`.
- **map-scope-start-confirm**: L · Go Map · scope · `click 29 2` Remove · `click 49 22` [Remove] · `click 7 0` surface · `click 10 2 right` · `click 20 6` Include in scope → `┏ Start the target scope?`.
- **map-creds**: L · Go Map · `click 23 0` (`creds`).
- **map-import-scan**: L · Go Map · `click 114 39` (`Space menu` status hint) · `click 55 35` (`palette` in the Space menu) · `click 30 13` (`Target: Import scan…`). The node menu and the Space menu have no import row.
- **map-scan-nmap**: same path, then `Target: Scan with nmap…` → `Scan with nmap` form, `nmap is not installed · Enter shows how to install it`.
- **map-peek (80x24)**: L · Go Map · `click 15 3` · `click 49 23` (`v peek` hint) → rule `─ 9001 http on 127.0.0.1 ─── service · in scope ─`.
- **map-surface-empty** (failed): the filter needs typed text. I tried node menu → Exclude from scope, then clicking the `in scope` chip. The chip turned into `clear  1 host` and the tree collapsed to the excluded host plus its service. No empty state.
- **findings-lens**: L · `click 10 6` → empty state `No findings yet / Right-click a request in any tool`.
- **findings-list / detail**: L · Go Traffic · `click 20 5 right` (request #4) · `click 30 11` (`Create finding from this`, toast `✓ Created F-1`) · L · Go Findings.
- **findings-viewer**: … · `click 80 13` (Evidence row) → `Evidence 1 · Request │ Response`.
- **findings-evidence-remove**: … · `click 80 13 right` · `click 80 14` (`Remove selected item`) → `Remove this evidence?`.
- **findings-status-menu**: … · `click 64 3` (only selects the row; the hint says `Enter menu`) · `click 64 3 --double` → the Draft/Confirmed/… menu.
- **findings-cvss-edit**: … · `click 64 5 --double` → metric grid `▾ 0.0 None CVSS:4.0/…`.
- **findings-list-menu**: … · `click 20 6 right` → `Pivot · F-1` with New/Set status/Delete/Export/Import.
- **findings-export / import / delete-confirm**: list menu → `Export findings…` (row 21) / `Import findings…` (row 22) / `Delete finding…` (row 10). Clicking `[ Import ]` showed the error variant `Not imported · ~/hexe-findings.json: no such file`.
- **findings-header-menu**: `click 10 5 right` on the header → `Sort by …` rows.
- **findings-duplicates-menu** (partial): created F-2 (#19) and F-3 (#5), both `GET /account`. F-3 shows `Notice  Possible duplicate of F-2`. Double-clicking the notice jumps to F-2. Right-clicking it gives the pivot menu with `Merge evidence into F-2… m` and `Don't suggest F-2 again`. I never saw a separate duplicates list.
- **signals-lens / oracle-off**: L · `click 10 7`.
- **oracle-consent** (failed): clicking `Settings › Oracle` in the pane text does nothing. Right-click on the pane does nothing. L · Go Settings · `click 5 8` Oracle · `click 50 6` on `interactsh` (single, again, double, right) only focuses the field; the hint says `Right next · Enter values`.
- **canary-workbench**: L · Go Signals · `click 18 0` (`canary`).
- **canary-menu / canary-new**: … · `click 10 8 right` → `New canary n` · `click 12 8` → bottom-row prompt `New canary label: _`. It has no buttons, and clicking elsewhere drops it.
- **jobs-lens / jobs-tools**: L · `click 10 8`.
- **jobs-run-form**: in the example project `click 110 1` (`+ Run a tool`) only toasts `External tools are unavailable in the example project`. With `start --no-example`: `click 30 5` (Temporary project) · `click 70 23` (`[ Keep lens ]` on the lens-default note) · L · Go Jobs · `click 110 1` → `┏ Run a tool`, all tools `✗`.
- **scans-tasks with a task**: `click 20 7` (Traffic #6) · `click 90 2` (request pane; clicking `F9 points` before this toasted `Insertion points apply to a request · focus one`) · `click 77 39` (`F9 points`) · `move 77 2` (legend `param.value q=hexe 2/9`) · `click 77 2` → `param.value · 11 checks match` · `click 80 15` (Checks ▸) · `click 30 24` (Reflected input) · L · Go Jobs · `click 13 0` (`scans`) → `scans · 1 task`.
- **scans-issue-detail**: … · `click 80 3`. **scans-task-menu**: `click 20 3 right`. **scans-rerun-form**: menu `Rerun scan with changes…` → `┏ Rerun scan … was 4 of 40 requests`.
- **browser-*** (failed): looked in the Space menu, the palette (Tools group, then wheel-scrolled about 300 rows of the full list: only `Settings: Browser`), Settings › Browser (Binary/Profile/Refuse out of scope, no launch) and Traffic's `proxy` source dropdown (all/proxy/sockets).
- **dashboard**: L · `click 10 15`. **extensions**: L · `click 10 16`.
- **extensions-row-menu**: … · `click 20 10 right` · `click 25 10` (`Load plugins`, 3 plugins) · `click 15 2 right` → Enable/Disable/Reload/Unload.
- **plugin-tab**: … · L · `click 10 18` (`◇ Hosts seen`) → `◇ Hosts seen hexe.demo · 0 hosts`. **plugin-actions-menu**: `click 116 0` (`[ ⋯ ]`).
- **80x24 pass**: replayed Map (surface, peek, node menu, Run submenu, run-info, scope + rule form/remove/import, creds, URLs through the node menu), Findings (list, detail, viewer after `scroll … down`), Signals (oracle, canary), Jobs (tools, scans, insertion → check through the Space menu `scan points`, task menu, rerun form), Dashboard, Extensions, plugin tab. Everything listed was reachable except map-card-param.

### 3. Friction log

**F-MB-01** `hidden-affordance` — The mouse's only way to change lens at 120 cols (no rail) is the lens name on row 0. It looks like a plain title.
```
 0 | Traffic  proxy · 127.0.0.1:9000  / filter…   static  20 │
```
Expected: a visible button or tab. What happened: I found it only by clicking it on a guess.

**F-MB-02** `hidden-affordance`, `no-mouse-path` (80x24) — A Map param card opens only by double-clicking a card `Params` row. A single click selects it and nothing else happens. At 80x24 a click or double-click on peek rows (`Params query fmt csv +1`, `URLs 1 found`) only moves focus to the peek (`Enter open · Esc back`).
Expected: a click opens it. What happened: I needed a double-click at 120 and found no way at all at 80.

**F-MB-03** `hidden-affordance` — `Import scan…` and `Scan with nmap…` are only in the palette. They are not in the node menu or the Space menu.
```
┃  Target: Scan with nmap…      n ┃
┃  Target: Import scan…         i ┃
```
Expected: the rows in the Map node menu. What happened: Space menu → palette was the only mouse path.

**F-MB-04** `inconsistent-binding` — The status line names the Space menu `Space menu` in some views and `M-; menu` in others (Scope, Canaries, Oracle, URLs, opened exchange). Some views have neither, e.g. Signals at 120 while the startup toast shows. Both labels open it when clicked.

**F-MB-05** `mouse-target-too-small` (targets vanish) — Toasts replace the clickable status hints and stay after the view changes. A keychain error from `creds` was still covering the hints in `surface`. `Loading plugins…` stays long after the plugins have loaded. `Recording the example session…` hides the hints at startup.
```
39 | 127.0.0.1 │ Intercept off ! Can't add a credential: no D-Bus session bus · start a keychain…
```

**F-MB-06** `layout-break` — The Scope view's first draw has no `Include (1)` heading: the rule sits on row 4 under a blank row. The heading appears after the next click. This happened at 120x40 and 80x24.
```
 2 |+ Include  + Exclude  Edit  Remove  Import…  Export…
 3 |
 4 |▸ [x] http 127.0.0.1 port 9000
 6 |Exclude (0)
```

**F-MB-07** `mouse-target-too-small` — Node menu rows move after the menu opens (pivot rows such as `Orchestrate` load late). A click aimed at `Exclude from scope` landed on a separator. Another click was refused with `The menu changed · click the row again`.

**F-MB-08** `no-mouse-path` — The toast `✓ Created F-1 · Alt+Shift+F goes there` can't be clicked. The new finding is only reachable by L → Go to Findings.

**F-MB-09** `hidden-affordance` — Double-clicking the `CVSS 4.0 not set · Enter sets one` row opened the editor. It also wrote a default vector straight away: severity went from `Info` to `follows CVSS (None)` and the version from v1 to v2, with nothing chosen.
```
 4 | Severity    follows CVSS (None)
 5 | CVSS 4.0    ▾ 0.0 None CVSS:4.0/AV:N/AC:L/AT:N/PR:N/UI:N/V
```

**F-MB-10** `hidden-affordance` — The Status values (`[Draft] Confirmed False positive Fixed`) look clickable, but a click only selects the row (`Enter menu`). A double-click opens the status menu at rows 10–16, far below the clicked row 3.

**F-MB-11** `hidden-affordance` — Double-clicking `Notice  Possible duplicate of F-2` jumps to F-2. I found no duplicates list. Merging is only in the right-click pivot menu.

**F-MB-12** `no-mouse-path`, `dead-end` — Oracle can't be turned on by mouse. The pane text `Turn it on in Settings › Oracle` isn't a link. In Settings › Oracle the choices `[none]  interactsh  hexe-oracle` ignore click, double-click and right-click (`Right next · Left prev · Enter values`).

**F-MB-13** `text-input-required` — New canary opens a bottom-row prompt `New canary label: _` with no buttons. Clicking anywhere silently cancels it. Rename, delete, hits and hit detail all wait on that first canary.

**F-MB-14** `no-mouse-path` — In the example project, `+ Run a tool` only toasts. The empty state says `In your own project n runs one`, a key. The run form appeared only after I opened a temporary project.

**F-MB-15** `hidden-affordance` — Insertion points: clicking `F9 points` while the list has focus toasts `Insertion points apply to a request · focus one`, so you must click the request pane first. Points show up only on hover, in the legend line. A click on a cell that isn't a point (e.g. the `=` in `q=hexe`) silently leaves the mode. After a check starts the mode stays on (`Esc leave`), and the only mouse exit is clicking a non-point. At 80x24 the opened exchange has no `F9 points` hint, so I used the Space menu → `scan points`.

**F-MB-16** `no-mouse-path` — HEXE's browser: chromium is installed, but no mouse-findable entry exists. I checked the Space menu, the palette's Tools group, Settings › Browser and the Traffic source dropdown. browser-confirm, the strip, refused hosts and reset were all unreached.

**F-MB-17** `text-input-required` — The command palette only filters by typing. With the mouse you wheel through hundreds of rows. It wraps from `Navigation: Confirm` to the top with no position indicator.

**F-MB-18** `focus-unclear` — In a focused Findings Detail or Extensions Details pane, the selected row has no glyph. Only the header `━ ▸` shows pane focus, and the row selection must be colour. A right-click in Canaries dropped the pane's focus header (`─ Canaries ─`) while the menu was open.

**F-MB-19** `dead-end` — With the host excluded, clicking the Map `in scope` chip turned the context line into `clear  1 host`. The tree collapsed but still listed the excluded host. It was unclear whether the filter was on or off, and no empty state appeared.

**F-MB-20** `layout-break` — At 80x24, Findings Detail cuts off its choice rows: `Status [Draft] Confirmed` loses False positive/Fixed/Retest, and `Severity None [Info] Low Medium` loses High/Critical. No horizontal cue shows. Evidence sits below `↓ 1 more`.

**F-MB-21** `hidden-affordance` — The extensions list is empty until `Load plugins` (right-click). After loading, the demo plugin's `Hosts seen` tab shows 0 rows, so plugin-row-menu is unreachable.


---

## Group C

## Navigation report: mouse-only, group C (Apprentice, Recast, Ritual, Insertion points and Quick Cast, Transmuter, Comparer)

Session `msC`. Size is 120x40 unless noted. `start` means the example project (`--example`). No key events were sent.

Abbreviations used in the paths:
- **LC** = `click 2 0`, the lens chip at the left of the context line. It opens the Go-to menu.
- **GT X** = click the "Go to X" row in that menu: Apprentice `10 9`, Recast `10 11`, Ritual `10 12`, Transmuter `10 13`, Comparer `10 14`, Traffic `10 3`.
- **PAL** = click `^P palette` in the status-line hints.
- **SEND-R** = `click 20 7 right` on Traffic row #6, then `click 25 7` (Send to Recast).

Way back to the start view: **LC, then GT Traffic (2 clicks)**, from every lens and tool unless stated otherwise.

Counts (95 ids): **yes 60 · partial 7 · no 16 · n/a 12**.

### 1. Summary table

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

### 2. Path per surface (exact, from a fresh launch)

#### Apprentice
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

#### Recast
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

#### Ritual
1. `click 20 7 right`, `click 25 8` (Send to Ritual), LC, `click 10 12`.
2. Positions: `click 98 5` [Auto §] (6 positions), or `drag 18 4 22 4` + `click 77 5` [Add §].
3. `click 14 1` Payloads. Type `›` clicks (re-measured each time, since the `›` moves): Wordlist file → Numbers → … → Oracle payloads.
4. `click 24 1` Options. `click 112 1` ▶ Start → Results.
5. `click 10 7 right` opens the row menu; `click 20 20` Mark as A → `Results · 1 marked`, and the row shows `A`.

#### Insertion points and Quick Cast
- **Main path:**
  1. SEND-R, LC, GT Recast, `click 57 39` (F8 mode), `click 40 14` (Insertion points) → status `INSERTION 1/9 path.segment`.
  2. `click 19 3` → `┏ param.value · 11 checks match`.
  3. `click 25 13` New Cast… → `┏ New Cast → 127.0.0.1:9005`. Click Save `›` until it reads `config`.
  4. [ Run ] (`click 52 26`) → Ritual `1 Quick Cast: New Cast`, 256 results.
  5. Repeating with the same name gives `┏ Overwrite the saved Cast?`.
- **From file:** `click 25 13` (the row had moved after a saved Cast was added).
- **Quick Cast menu:** `drag 18 3 22 3`, `click 19 3 right`, `click 25 11`.
- **no-checks attempts:** `10 3` path.segment (4 checks), `19 3` param.value (11), `20 5` header.value:standard (8), `12 4` header:Host (1).

#### Transmuter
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

#### Comparer
1. In Traffic, `click 20 7 right`, then `click 25 11` (Send to Comparer (response)).
2. `click 20 21 right`, then `click 25 25`.
3. LC, `click 10 14`, `click 12 13` (Words).
4. `click 10 2 right` opens the item menu; `click 20 20 right` opens the diff menu.
5. `resize 70 24` shows the stacked layout.

#### 80x24 pass
Replayed the Apprentice sheet, Recast, Cast Settings, the Group dialog, the tab menu, insertion (through Space menu › scan points), New Cast, Run, Ritual tabs, Transmuter panels and recipe, and Comparer. Every surface I reached at 120x40 was still reachable. Changes at this size are logged in F-MC-26, F-MC-27, F-MC-28 and F-MC-30.

### 3. Friction log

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
