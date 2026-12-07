# Navigation report: mouse only, group A (session msA, iteration 1)

I used no key events at all. I sent HTTP requests from outside the app (curl through the proxy, and a local `python -m http.server` serving a 1.1 MiB text file and a corrupt PNG) only to set up preconditions: held requests, a truncated body, a failed render.
Action counts are mouse events (click, double-click, drag, scroll) counted from a fresh launch. `+ext` means the path also needs a request from outside the app.
In the "80x24 ok" column, `—` means the surface needs ≥150 columns, and "not tried" means I did not replay it at 80x24.
Note on wide characters: the harness `text` output index equals the screen column, so the click columns below are exact.

## 1. Summary table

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

## 2. Paths per surface (from `harness log`, coordinates at 120x40 unless noted)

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

## 3. Friction log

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
