# hexe screen inventory (UI audit 2026-11-24)

Written by the inventory agent (`inv`) from code on branch
`ui-audit/2026-11-24`. **Code research only: nothing here was confirmed in
the running app.** The coordinator confirms the list against the app;
section 20 lists what most needs that check.

Conventions:

- Paths are relative to `crates/hexe-tui/src/` unless they start with
  `assets/` or `docs/`. `R:` is the main render function, `H:` the main
  action handler.
- "Context" is the keymap chain, innermost first (`global` implied); see
  `keymap.md` section 1.
- Status: **built**, **partly** (what is missing), **classic-only**
  (drawn only with `[ui] shell = "classic"`), **stub**, **planned**.
- Empty / loading / error strings are quoted from code with their line.
  `{…}` placeholders are filled with the live key label at run time.
- 146 screen ids. Each id is a capture folder name and a finding prefix.

## 0. How the screen is put together

Two shells draw the same tools (`shell/mod.rs:49`): **lens** (the default,
frameless panes, a context line on row 0, a rail from 150 columns) and
**classic** (`[ui] shell = "classic"`: tool tab bar, framed panes, sub-tab
strips). The audit runs the default, lens.

Frame (`ui/mod.rs:62 render`): row 0 context line (lens) or tab bar
(classic) · body = the active tool · optional 3-row tip strip · 1-row
status bar. Below 60×16 the too-small notice replaces everything
(`ui/mod.rs:54-56`). Over that: at most **one** overlay
(`app.rs:154 Overlay`: Palette, Dialog, Menu, Projects, Help, Walkthrough,
Terminal, Apprentice, Quick, GoToId, Tutorial), then the tutorial layer,
then a tour box, then hover paint.

Lens width levels (`shell/levels.rs:22-24`): under 100 columns one column
(list, or the opened exchange); 100–149 list │ exchange; from 150 rail │
list │ exchange.

Lenses and their views (`shell/lens.rs:67-151`). A lens is a name for one
or more tools:

| Lens | Views (context-line switcher) | Tool behind it | Opens with |
|---|---|---|---|
| Traffic | all · proxy · sockets | Logger · Proxy history · Proxy WebSockets | `lens.traffic` → `proxy.show_history` |
| Held | none | Proxy intercept | `lens.held` → `proxy.show_intercept` |
| Map | surface · scope · creds | Target | `lens.map` → `tab.select.5` |
| Findings | none | Findings | `findings.show` |
| Signals | oracle · canary | Oracle · Canary | `lens.signals` → `oast.show` |
| Jobs | tools · scans | Tools (Jobs panel) · Scanner | `lens.jobs` → `jobs.show` |
| Apprentice (bottom of rail) | inbox · thread · activity · cage · memory | Apprentice lens | `apprentice.show` |

"Places" that are not lenses (`shell/lens.rs:373 places`): Recast, Ritual,
Transmuter, Comparer, Dashboard, Extensions, Settings. Recast and Ritual
tabs (and scan tasks) are the **bench** items.

`ToolId::ALL` (`tools/mod.rs:124`, the classic tab order): Dashboard,
Proxy, Recast, Ritual, Target, Scanner, Transmuter, Comparer, Logger,
Findings, Tools, Oracle, Canary, Extensions, Settings, Apprentice.

Ways to reach anything: the navigation menu (`shell.go_menu`, `ctrl+g`),
the Space menu (`leader.open`, `space` on lists, `alt+;` anywhere), the
palette (`app.palette`, `ctrl+p`), the lens chip on the context line
(click → lens menu), the rail (≥150 columns), the classic tab bar.

---

## 1. Shell chrome

| id | Purpose | Status | Source | Context | Reach | Notes / states |
|---|---|---|---|---|---|---|
| `shell-context-line` | Row 0 under lens: lens chip, view switcher, filter slot, quick-filter chips, crumbs, badges, count. Replaces tab bar, sub-tab strips and filter-bar rows. | built | R: `shell/context_line.rs:1609 render`, fit `:1504`; data from each tool's `ToolView::context_line`; drawn from `ui/mod.rs:152-206` | the focused pane's chain (filter slot: `text_input`) | always (lens). Chip click → `shell.lens_menu`; collapsed switcher click → `shell.view_menu`; every element is a `Button` | Gives way by rule (module docs `:17-40`); check at 80/120/200. Recast's line is a target slot plus attempts strip. |
| `shell-exchange-line` | Header over the exchange column: `#id · source · time`, comment right-aligned. | built | R: `shell/exchange_line.rs:92` | n/a | appears with an exchange column (≥100 cols) or an opened exchange | With no rail the line starts with the lens chip (click → lens menu, `:117`). |
| `shell-rail` | Left column from 150 cols: project, lenses with counts, Bench items, Apprentice block, Proxy block. | built | R: `shell/rail.rs:258`; model `shell/app_rail.rs:100`; H: `shell/app_rail.rs:161 rail_handle` | `list > rail` when focused | `shell.rail_focus`, `shell.rail_toggle` (no chord), Tab order rail → list → exchange, `shell.bench` (Space ▸ App `b`); every row is a `Button` | Width ≥ 150 and not hidden. Empty bench: `nothing pinned` (`rail.rs:19`). Unknown count `–` (`rail.rs:500`). Proxy block click opens Held, never toggles. |
| `shell-tab-bar` | Classic shell tool tabs, `‹ ›` overflow markers, project label. | classic-only | R: `ui/tab_bar.rs:132` | n/a | `[ui] shell = "classic"`; `tab.next/prev`; click `Tab(i)`; wheel on the bar | Project label click → `app.project_open`; right click → project menu. |
| `shell-status-bar` | One row: left (tool › pane, or lens › position), middle (listener, intercept state and pending count, Oracle chip, TLS-refused chip, Apprentice chip, project when the tab bar/rail has no room), right (toast, else key hints from the live keymap). | built | R: `ui/status_bar.rs:1709`; hints `:197`; middle `:570`; Apprentice chip `:1384` | n/a | always. Clickable: hints (`:1131`, `:2062`), `N pending` → Held (`:1960`), Oracle chip, Apprentice chip (left: toggle window; right click: chip menu), project (`:1997`) | Under lens the focused editor's status (caret, selection, caveat) is drawn here (`:1558`). Gives way in a fixed order (module docs). |
| `shell-mode-bar` | Status-bar form while a mode is on: insertion mode chip and hints; Mark rows (`N marked`); Resize panes (`at minimum`). | built | R: `ui/status_bar.rs:1018 render_insertion_bar`, `:1144 render_mode_bar`; cues `ui/mod.rs:352 render_modes` | `insertion` / `mark_rows` / `resize` | enter the mode (rows `mode-*` below) | Mode name is a `Button` (`:1347`). |
| `shell-toast` | Transient message in the status bar's right segment. Levels Info/Success 4 s, Warn 6 s, Error 8 s; glyphs none / `✓` / `!` / `✗`. Max 44 cells. | built | `toast.rs:12-47`; shown by `AppState::toast` `app.rs:1558`; drawn in `ui/status_bar.rs` | n/a | any action | Only the newest toast shows. **No toast history was found**: the Dashboard "Event log" pane is a placeholder (see `dashboard`), so an expired error toast has no retrievable record except the log file. |
| `shell-too-small` | Notice below 60×16: `Terminal too small`, the size, `hexe needs at least 60×16`, `Enlarge the window or reduce the font size.`, `<quit key> quits`. | built | R: `ui/mod.rs:476` | chain unchanged | shrink the terminal | Menus, palette, help, Apprentice window, quick menus, prompts, tutorial card and "Your terminal" are hidden; a Dialog still shows (`ui/mod.rs:226-246`). A too-small dialog variant exists: `Terminal too small to review this command` (`ui/overlay.rs:389`, `:486`). |
| `shell-hover` | Hover highlight of the control under the pointer. | built | `ui/mod.rs:447 paint_hover` | n/a | move the mouse | Judge with `.ansi` captures. |

## 2. Quick menus, palette, help, generic menu

| id | Purpose | Status | Source | Context | Reach | Notes / states |
|---|---|---|---|---|---|---|
| `ovl-go-menu` | Navigation menu ` Go to `: lenses with counts (lens) or tools (classic), bench items 1–9, Recast/Ritual new item, Transmuter, Comparer, Settings, Extensions, Learn block (tutorial, practice, example project). | built | R: `ui/quick_menu.rs:219`; rows `shell/app_quick.rs:142 go_rows`; run `:607` | `go_menu` | `shell.go_menu` `ctrl+g` (from text entry too); rail `Bench` label; Space ▸ App `bench` when no rail | Letters are row keys; arrows/Tab/Home/End move. |
| `ovl-mode-menu` | Mode menu ` Mode `: Insertion points, Mark rows, Resize panes, Intercept. | built | R: `ui/quick_menu.rs:219`; rows `shell/app_quick.rs:233`, `shell/quick_menu.rs:693` | `mode_menu` | `shell.mode_menu` `f8` | Rows show state/disabled reasons (e.g. no split: `shell/app_quick.rs:920`). |
| `ovl-space-menu` | Space menu above the status line, four groups: Go, Act (recast, ritual, pick scan points…, cast a check…, compare with…, transmute…, pipe to shell…, copy as…, make a finding), Find (filter, search bodies, pivot, go to id…, palette), App (bench, event log, extensions, settings, variables…, hooks…, keys, quit). | built | R: `ui/quick_menu.rs:511 render_space`; rows `shell/app_quick.rs:280`, `shell/quick_menu.rs:624-690` | `leader` | `leader.open`: `space` in list contexts, `alt+;` everywhere; clickable status hint | Act rows are looked up in the selection's context menu, so they disable with its reasons. On a Map row Act is include / exclude / run ▸ / in Traffic. `variables…` and `hooks…` have no letter. Narrow columns use short names (`quick_menu.rs:641`). |
| `ovl-prompt-line` | One-line prompt above the status line, three kinds: **Go to id** (`#`, placeholder `request id`), **Pipe to shell** (`$`, `command · stdin is the selection, else the message`), **Set variable** (`=`, `name · the selection becomes its value`). | built | R: `ui/quick_menu.rs:682 render_go_to_id`; state `shell/quick_menu.rs:549-600`; H: `shell/app_quick.rs:708-810`, `verbs/app.rs:316`, `:577` | `text_input` | `find.go_to_id` (Space ▸ Find `g`), `pipe.to_shell` (Space ▸ Act `v`, editor menu ▸ Selection), `vars.set_from_selection` | Errors inline: `type a request id`, `not a number`, `ids start at 1`, `no id is that large` (`quick_menu.rs:603`); `type a command`; `type a name`, `letters, digits, _ - . only`, `that name is HEXE's`. Busy: `running… · Esc cancels`. |
| `ovl-palette` | Command palette: fuzzy list of every bindable action with its live chord, the active tool's rows first. | built | R: `ui/overlay.rs:219 render_palette`; state `palette.rs:192`, H: `palette.rs:418` | `palette` | `app.palette` `ctrl+shift+p` / `ctrl+p`; Space ▸ Find `p` | No-match state: check in app (not located in code). Rows are `PaletteRow` (press selects, release runs). |
| `ovl-help` | Keyboard shortcuts overlay: `Here`, `Global · <category>`, Getting started, Mouse, Terminal notes, `Elsewhere`; type to filter. | built | R: `ui/help.rs:178`; content `help.rs:549 groups`; H: `help.rs:793` | `palette` | `app.help` `?` / `f1`; Space ▸ App `?` | Rows "First-run walkthrough…" and "Choose your terminal" are clickable. `?` again closes. Max width 100. |
| `ovl-context-menu` | Generic context menu widget with submenus, check marks, disabled reasons, section headers, overflow paging. Leads with the pivot section when the selection is a graph node. | built | R: `ui/menu.rs:346`; state `menu.rs:391`, H: `menu.rs:845`; built in `app.rs:2359 open_menu`, `:2825 build_menu` | `menu` | `nav.context_menu` `shift+f10` / `menu` / `alt+m`; right click | Max width 56. Letter jumps and runs a unique row. Shared entry builders: `menu.rs:980 send_entries`, `:1009 copy_as_entries`, `:1023 editor_entries`, `:1149 pivot_entries`. Stale click: toast `The menu changed · click the row again` (`menu.rs:434`). |
| `menu-pivot` | Pivot popup = the context menu's first section for the selected node (request, finding, host, service, param, cookie): Send / Scan / Related / Evidence / Enrich / Orchestrate groups, with a muted `loading…` row until the engine answers. | built | `menu.rs:1120-1149`; `app.rs:2359`, run `app.rs:2961 run_pivot`, `:3055 complete_pivot` | `menu` | `graph.pivot_open` `.` on lists; Space ▸ Find `.`; right click | Needs a selection that resolves to a node. Orchestrate rows only for in-scope hosts with an installed tool. See section 19 for the Graph-node pivot under lens. |
| `menu-lens` | Lens menu: the seven lenses (checked), then the places. | built | `app.rs:2453` | `menu` | click the lens chip; `shell.lens_menu` (no chord) | |
| `menu-view` | Menu of a collapsed view switcher / tab strip. | built | `app.rs:2506` | `menu` | click a collapsed switcher; `shell.view_menu` | Toast `No other views here`. |
| `menu-project` | New project…, Open project…, Recent projects, Save project as… (`only a temporary project`). | built | `app.rs:4712` | `menu` | right click the project label (tab bar / rail / status bar) | |
| `menu-apprentice-chip` | Open window, Open lens, Halt (`the server is not running`). | built | `app.rs:4733` | `menu` | right click the Apprentice status chip | |
| `menu-copy-as` | `Copy as`: Copy URL, Copy as curl command, Copy as HTTP request. | built | `shell/app_quick.rs:825` | `menu` | `act.copy_as` (Space ▸ Act `y`) | Toast `Copy as · nothing to copy here`. |
| `menu-quick-cast` | Quick Cast: `Quick Cast · <taxonomy / any check>`, one row per check for the selected bytes. | built | `verbs/app.rs:120`, menu `:36`, run `:164` | `menu` | `scan.quick_cast` (Space ▸ Act `z`; editor menu) | Requests only, needs a selection of whole characters. Empty: `No checks loaded` (`add a check file`). Toasts `Quick Cast · select whole characters`, `Quick Cast · the request changed`. |
| `menu-hooks` | Hooks menu: Global / Project hooks as toggles, broken-file rows, Reload hooks. | built | `hooks/app.rs:183-209`, menu `:115` | `menu` | `hooks.show` (Space ▸ App `hooks…`, palette) | Empty: `No hooks yet. Create hooks.toml in the project / folder or next to config.toml · docs/CONFIG.md`. Toggles last for the session only. |
| `menu-marked` | `Act on N marked`: per tool (Traffic: Highlight ▸, Copy N URLs, Delete N requests…; Recast bench: Group N items…). | built | `shell/app_quick.rs:1019`; tool `marked_menu` | `menu` over `mark_rows` | `mark.act` `enter` / `.` in Mark rows | Toast `Nothing marked · <key> marks a row`. |

## 3. Modes

| id | Purpose | Status | Source | Context | Reach | Notes |
|---|---|---|---|---|---|---|
| `mode-insertion` | Insertion-reveal mode over a request editor: candidate points highlighted, legend row (`taxonomy name=value n/N`), checks menu per point, marks. | partly: marks exist but there is no multi-point scan (legend says `N marked (no scan-all yet)`, `tools/insertion/mod.rs:221-229`); not available on the Intercept editor (`tools/proxy/mod.rs:2521`) | view `tools/insertion/mod.rs`; legend drawn `ui/mod.rs:301`; H: `app.rs:2546-2780` | `insertion > <tool chain without text entry>` | `insertion.toggle` `f9` / `alt+g`; Mode menu `i`; Space ▸ Act `c`; hover/click a point | Hosts: Recast request, Proxy history request. Toasts: `Insertion mode · Tab next · Enter for checks · Esc leaves`, `No insertion points in this request`, `Insertion points apply to a request · focus one`. Leaves when the lens or view changes. |
| `menu-insertion-checks` | Dropdown `<taxonomy> · N checks match`: `Quick scan for X` rows with severity. | built | `tools/insertion/mod.rs:264`; `app.rs:2705` | `menu` | `insertion.open` `enter` / `space`; click a point | Empty row `No checks match` (`no check's contexts match this point`). Fires a scope-checked quick scan → `scans`. |
| `mode-mark-rows` | Mark rows: `+` cue on marked rows, then act on all. | built | `shell/app_quick.rs:876`, `:952 mark_handle`; cue `ui/mod.rs:352` | `mark_rows > <list chain>` | `mode.mark_rows` (Mode menu `m`) | Only lists that take marks: Traffic proxy list, Recast bench (lens). Cap toast `Marked the first N rows · the cap`. |
| `mode-resize` | Resize panes: arrows move the active split, heavy gutter cue, saved on leave. | built | `shell/app_quick.rs:891`, `:1053 resize_handle` | `resize` | `mode.resize` (Mode menu `r`); outside the mode `shift+f11` / `ctrl+f11` / `ctrl+shift+f11`; mouse drag on a gutter | Needs a tool with a split. |

## 4. Dialog widget and app-level dialogs

All use `dialog.rs:290 Dialog`, drawn by `ui/overlay.rs:861 render_dialog`
(max width 58, or sized to content up to 100; buttons `draw_buttons :1170`).
Chain: bare `global`; hard-coded keys in `keymap.md` section 7. Answer
routing: `app.rs:2073 overlay_action`, `:3328 answer_dialog`.

| id | Title / content | Source | Reach |
|---|---|---|---|
| `dlg-widget` | The shared confirm / destructive / affirm dialog: consequence lines (max 4), optional checkbox, toggles, extra lettered buttons, key line; destructive ones default to Cancel and arm on the trigger chord pressed again. | `dialog.rs:402-570`, `ui/overlay.rs:861` | every `dlg-*` row |
| `dlg-command-review` | Dialog with a command block (argv review), scrollable; too-small variant `Terminal too small to review this command`. | `dialog.rs:379`, `:709`; `ui/overlay.rs:554-800` | Run confirms, Jobs run, browser launch |
| `dlg-quit` | Quit confirm listing what is held or running (`<quit> quits · Esc stays`). | `app.rs:4264`, `dialog.rs:402` | `app.quit` `ctrl+q` (again confirms); Space ▸ App `q` |
| `dlg-switch-project` | `Switch project?` (affirm, or destructive when work is held). | `app.rs:4657` | project picker row |
| `dlg-save-project-as` | `Save project as?` | `app.rs:4682` | `app.project_save_as` |
| `dlg-config-broken` | `Config file not loaded` → `[ Open Settings ]` / `[ Continue with defaults ]`. | `config/app_notice.rs:122-134` | at start with a broken file (toast instead if another overlay is up) |
| `dlg-db-damaged` | `Project database was damaged` notice. | `config/app_notice.rs:57-95` | at project open |
| `dlg-shell-default-note` | `The lens shell is now the default` → `[ Keep lens ]` / `[ Use classic ]`. One time. | `shell/default_note.rs:36`, `:95` | existing user without `[ui] shell`; never in `--temp`/example |
| `dlg-example-open` | `Start the tutorial?` / `Open the example project?` → `[ Restart ]`, extra `[ Without sending ]` (`w`). | `tutorial/app_example.rs:164-192` | `example.open`, `tutorial.start` outside the example |
| `dlg-example-close` | `Close the example project?` | `tutorial/app_example.rs:216` | `example.close` |
| `dlg-tutorial-reset` | `Forget tutorial progress?` | `tutorial/app_tutorial.rs:1132` | `tutorial.reset`; Settings › Tutorial button |
| `dlg-pipe-output` | `Pipe · exit N · N ms`: command, stdout/stderr preview → `[ To Transmuter ]` (`t`) `[ Copy ]` (`c`) `[ Replace ]` `[ Close ]`. | `verbs/app.rs:354-448` | after a Pipe to shell run. `No output · Esc closes`; toasts `Pipe did not run · why`, `Pipe ended while another window was open · output not shown`. |
| `dlg-variables` | `Variables · <target>`: list of `{{name}}` values → `[ Reload ]` (`r`) `[ Close ]`. | `verbs/app.rs:618-700` | `vars.show` (Space ▸ App `variables…`). Empty: `No variables yet.` plus a `variables.toml` example; `! … variables.toml did not load`. |

Tool-owned dialogs are listed with their tool (`dlg-*` rows below).

## 5. Traffic lens (Proxy history, Logger, WebSockets, peek, exchange)

Tool handler: `tools/proxy/mod.rs:2641 handle` → `:1005 handle_apis` →
`:1107 dispatch`; render `tools/proxy/render.rs:217`. Views:
`View::{Intercept, History, WebSockets}` (`mod.rs:233`).

| id | Purpose | Status | Source | Context | Reach | Empty / loading / error and notes |
|---|---|---|---|---|---|---|
| `traffic-proxy` | Traffic › proxy: the lens request list (`# Method Host Path Status Size`, optional size bar, Type, Time; constant columns fold into crumbs; minimap in the last cell). | built | R: `tools/proxy/lens_list.rs:869` (plan `:428`); context line `render.rs:116 history_line` | `list > history > proxy` | `lens.traffic` (Go `t`), `proxy.show_history` `ctrl+shift+h` / `alt+shift+h`, switcher `proxy` | Empty `No traffic yet / Point your browser at {listener} / …` (`mod.rs:126-130`), plus `Recast and Ritual requests are in Logger` (`render.rs:523`). Loading `Loading history…` (`render.rs:608`). Error `History unavailable` (`:599`). Filtered `No matching items / N items hidden by the filter` (`:629`). |
| `traffic-filter` | Filter in the context line: text field (150 ms debounce; Enter applies, Esc restores), chips `2xx 3xx 4xx 5xx static scope` (+ `params`, `mime:` while set), `N new` badge, count. Comment field and "search bodies" (`bodies:` prefix) reuse the slot. | built | `tools/proxy/filter.rs`; `render.rs:66 LENS_CHIPS`, `:741`, `:808`; H: `mod.rs:702-745` | `text_input > list > history > proxy` | `nav.search` `/`; `history.filter.*` (only `clear` = `x` has a key); `history.comment` `c`; `find.search_bodies` (Space ▸ Find `;`); click | Proxy filter is plain substring; structured terms (`host:` `status:` …) are Logger-only (`filter.rs:183`). Toast `No scope rules · every row stays` (`mod.rs:1182`). |
| `traffic-row-menu` | Row menu: pivots, send entries, Send to Transmuter, Comparer rows, Copy as, Highlight ▸ (colours, None), Comment…, Delete…. Header menu: sort and column toggles. Crumb menu: `Show column X` / `Copy <value>`. | built | `tools/proxy/mod.rs:1660`, `:1715`; `lens_list.rs:324` | `menu` | right click / `alt+m`; `.`; header click sorts | Toasts `Select a history item first`, `Request still loading · try again`, `X is not sortable`. |
| `dlg-history-delete` | `Delete history item?`; marked: `Delete N requests?` | built | `tools/proxy/mod.rs:858`, `:936` | dialog | `history.delete` `delete`; menu | |
| `traffic-exchange` | The selected exchange: request │ response. Beside the list from 100 columns (`v` moves focus), or opened over the body with Enter (Esc back). Request switch `brief  raw  hex`, response `raw  render`; `derived · …` enrichment line. | built | R: `tools/proxy/lens_render.rs:17`; lens state `tools/peek.rs` (TrafficLens, `:393`); H: `mod.rs:1331-1560` | `editor > proxy` | Enter on a row; `v`; click | Empty `No request selected / Select one in HTTP history / …` (`mod.rs:145`), `No response selected`. Loading `Loading {id}…`. Error `Cannot show {id}` + reason (`mod.rs:628`). No response: outcome + `Only the request was recorded` (`render.rs:1223`). Read-only editors; truncation caveat `Showing first 256 KiB of …`. |
| `traffic-peek` | Peek under the list (≤10 rows, list keeps 5; side by side from 110 cells): `#id · source · time`, `brief  raw` switch. | built | R: `tools/peek.rs:1007`; sizes `:57-64` | list keeps focus | `traffic.peek` `v` (under 100 columns) | Lens only (`Peek and views need [ui] shell = "lens"`). `Too short for a peek`. `The peek shows brief or raw · Enter for hex`. Not resizable. |
| `view-brief` | Brief view of a message: start line, headers not folded, `+N name · name` fold line, body. Read-only. | built | `tools/brief.rs:213` | hard-coded keys when focused (`tools/peek.rs:253`) | `view.brief` / `view.raw` / `view.hex` (palette and the switch; no chord) | Insertion mode switches to raw first. |
| `traffic-all` | Traffic › all = the Logger: every tool's requests (`# UTC Tool Method Host URL Status …`), source chips (`from` proxy recast ritual ffuf, scanner/ext while on), pause, clear, structured filter. | built | R: `tools/logger/render.rs:174`; H: `tools/logger/mod.rs:897` | `list > history > logger`; `editor > logger` | switcher `all`; `tab.select.9`; pivots (`ShowLoggerFilter`) | Empty `Nothing logged yet …` (`mod.rs:97`). Paused `Logging paused / N requests left out so far / {key} resumes`. Cleared `Log cleared … Right-click › Show cleared and paused requests` (`render.rs:558`). `Loading the log…`, `Log unavailable`, `No matching requests` (`:676-704`). No Raw/Render switch, no Mark rows. Scanner/extension chips: `nothing records from those tools yet` (`render.rs:130`). |
| `dlg-logger-clear` | `Clear the log?`; `Delete this request?` | built | `tools/logger/mod.rs:586`, `:847` | dialog | `logger.clear` (no chord; chip, menu); `history.delete` | |
| `traffic-sockets` | Traffic › sockets: WebSocket message table (`# Conn Dir Type Length UTC Flags URL`), chips direction / type / `edited` / `hex` / `clear`, message viewer (text or hex). No connections list. | built | R: `tools/proxy/websockets.rs:1200`; H: `:727`, commands `:637`; context line `:1243` | `list > websockets > proxy`; `editor > websocket_message > proxy` | switcher `sockets`; `proxy.show_websockets` `ctrl+shift+w` / `alt+shift+w` | Empty `No WebSocket messages yet / Open a page that uses WebSockets through {listener} / …` (`:72`). `Loading…`, `No matching messages`, `WebSockets history unavailable` (`:1357-1374`). Viewer `Empty message`, `Cannot show {id}`, `This message was deleted`. Under lens the message is a peek. WS intercept toggles only in its menu and the palette. Needs a WebSocket through the proxy. |
| `proxy-history-classic` | Classic HTTP history table with sub-tab strip, filter bar row, bordered request/response panes with `Raw | Render` chips. | classic-only | R: `tools/proxy/render.rs:486`, `:1106`, strip `:241` | as lens | `[ui] shell = "classic"` | Same states as lens. |

## 6. Held lens (Proxy intercept)

| id | Purpose | Status | Source | Context | Reach | States and notes |
|---|---|---|---|---|---|---|
| `held` | Intercept queue: toolbar `[ Forward ] [ Drop ] [ Forward all ]` · `[ Intercept is on/off ] [ Responses on/off ]`, editable message editor (`Intercept · request 2 of 3 · edited`), `Pending · N` list. | built | R: `tools/proxy/intercept_render.rs:46`; H: `tools/proxy/intercept.rs:1390`, Forward/Drop `mod.rs:1017` | `editor > proxy` with a message, else `proxy`; pending `list > proxy` | `lens.held` (Go `h`), `proxy.show_intercept` `ctrl+shift+i` / `alt+shift+i`; `proxy.intercept_toggle` `ctrl+t`; `proxy.forward` `ctrl+f`; `proxy.drop` `ctrl+d`; status `N pending`; rail Proxy block | Off: `Intercept is off / {toggle} turns it on / Requests then wait here to be edited`. On: `Intercept is on / Waiting for requests to {listener} / {toggle} turns it off` (`intercept.rs:149-165`). `Nothing pending`. `Loading the message…`. Framing warning in the border: `! Content-Length 12 ≠ body 15 · <key> fixes`. No dialogs. Toasts `intercept.rs:497-594`. Needs intercept on and traffic. |
| `held-menu` | Forward, Drop, Forward all, Fix Content-Length, then editor entries (message) or send / Comparer / copy-as (queue). | built | `tools/proxy/mod.rs:1806` | `menu` | right click / `alt+m` | Request-only rows disabled for responses and WebSocket messages. |

## 7. Recast (bench)

Tool: R `tools/recast.rs:2224` → `tools/recast/render.rs:46`; H
`tools/recast.rs:2128` (group → settings → view → render → `handle_action
:2614`).

| id | Purpose | Status | Source | Context | Reach | States and notes |
|---|---|---|---|---|---|---|
| `recast` | Request editor │ response viewer for one bench item; context line with tab switcher, target slot, attempts strip. | built | lens panes `tools/recast/render.rs:977` (request), `:1162` (response); context line `:441` | `editor > recast` | `recast.switch_to` `ctrl+shift+r` / `alt+shift+r`; `recast.send_to` `ctrl+r` from any message (never sends); Go ▸ `Recast, new item` (`r`); rail bench | Empty `No request yet / {recast.send_to} on any message sends it here / Or paste a request or curl command`; `No response yet / Appears after you send the request` (`recast.rs:224-241`). In flight `Sending… / {nav.cancel} cancels`, `Cancelling… / Waiting for the connection to close`. Error `Request failed / err / Check the target and send again` (`render.rs:1572-1610`). Group member `Not sent / why`. Body not kept: `⋯ body in Traffic #12`. |
| `recast-action-bar` | `[ Cast ]`/`[ Cancel ]`, `[ Cast group ]` + group chip, `[ Follow redirect ]`, `[ Group… ]`, `[ Cast Settings ]`, `[ + New ]`. | built (lens only) | `tools/recast/bar.rs:133`, R `:346` | n/a | mouse; `recast.cast` `ctrl+space` / `f5`; `recast.cancel` (Esc while sending) | Buttons give way by rank (`bar.rs:110-130`). Toasts `Set the target first · Enter sets it`, `Already sending · {nav.cancel} cancels`, `The engine is still starting · try again`. |
| `recast-target` | Target slot / bar: `not set · {k} or click to set it`; edit field `Enter sets · Esc cancels`. | built | `tools/recast/render.rs:494`, `:685`; H `recast.rs:1080-1103`; field `tools/recast/input.rs` | `text_input > recast` | `recast.edit_target` `ctrl+l`; click | |
| `recast-template` | Template notice row (`Template: #12 GET … · Cookie carried`) and picker menu (same-origin history requests, `Plain GET (no session)`). | built | `tools/recast/template.rs:99-209`; row `render.rs:772` | `menu` | `recast.template_change` `alt+t`; click | Only for tabs opened from a URL (`Only for tabs opened from a URL · Target sends them`). `No history for this origin · browse it…`. |
| `recast-attempts` | Attempts strip and history position: step through sent attempts and the draft. | built | `tools/recast/render.rs:532`; H `recast.rs:1141` | n/a | `recast.history_prev/next` `ctrl+shift+,`/`.` · `alt+left`/`right`; click an attempt | Toasts `This is the first request sent` / `This is the newest request`. |
| `recast-tabs` | Tab strip (classic) / switcher (lens): select, rename (double click, `f2`), close (middle click, `ctrl+w`), new (`ctrl+n`), reopen. Tab menu: Rename, Restore automatic title, Duplicate, Close, Close other tabs, Reopen closed tab, New tab. | built | strip `tools/recast/render.rs:596`; menu `recast.rs:979` | `menu` | `recast.tab_*` | |
| `dlg-recast-close` | `Close tab?` (`Recast #N has unsent edits`); `Close N other tabs?` | built | `tools/recast.rs:846`, `:942` | dialog | `recast.tab_close`, `recast.tab_close_others` | |
| `dlg-recast-rename` | Recast-drawn modal: `Enter renames · Esc cancels`, `Leave it empty to use the request line`, `[ Rename ] [ Cancel ]`. | built | R `tools/recast/render.rs:1656`; H `recast.rs:1320` | `text_input > recast` | `recast.tab_rename` `f2` | Not the shared dialog widget. |
| `dlg-recast-paste` | `Paste a curl command or raw request now` modal. | built | same | `recast` | `recast.paste_as_tab` (no chord; empty-tab menu) | Toast `Not a request or curl command`. |
| `recast-menu` | Pane menu: Cast request, Fix Content-Length, Fix Content-Length on cast ✓, editor entries (sends, Transmute, Quick Cast…, Selection ▸ Pipe to shell… / Set variable…, Cut/Copy/Paste, Convert selection ▸, Insert Oracle payload ▸, Copy URL/curl/HTTP, wrap, line numbers), Edit decoded…, Transmute selection…, Copy decoded. | built | `tools/recast.rs:1924`; `menu.rs:1023` | `menu` | right click / `alt+m` | The shared editor menu appears on every message editor. |
| `recast-group` | Groups: chip `group name · 3 of 3 · mode ▾`, mode menu, bench menu (Cast group, Rename, Change mode…, Collapse, Group…, Delete group…, Remove from group / Add to group…). | built (lens bench) | `tools/recast/group.rs:276`, `:316`, `:365` | `menu` | `recast.cast_group` `shift+f5`; `recast.group_mode_menu`; `recast.group_collapse` `ctrl+shift+f5`; chip click; bench right click | Toast `Not in a group · {recast.group_dialog} adds it`. Variable caveats `! no item captures n` (`tools/recast/vars.rs:41-52`). |
| `dlg-recast-group` | ` Group ` dialog, two states: **Add** (target group or New group…, Name, Mode, `Nothing is sent.`) and **Edit** (Name, Mode, Cookies shared, item list with scope status, per-item cookies, `[ + Capture ]` sub-form Name / Where / Expr, `[ Done ] [ Cancel ] [ Remove this item ] [ Delete group ]`). | built | R `tools/recast/group.rs:1710`, `:1785`, `:1958`, `:2288`; H `:863` | `recast_group > recast`; `text_input > recast` in a field | `recast.group_dialog` `ctrl+f5`; `[ Group… ]` | Own widget. `no items · Done deletes the group`. |
| `dlg-recast-group-confirm` | `Delete group?`; `Cast group?` (out of scope → `Cast anyway`). | built | `tools/recast/group.rs:718`, `:1218` | dialog | group actions | |
| `dlg-recast-follow` | `Follow redirect?` (`Nothing is sent unless you follow.`) | built | `tools/recast/settings.rs:926` | dialog | `recast.follow_redirect`; `[ Follow redirect ]` | Toasts `Not followed · out of scope: t`, `Nothing to follow · the shown attempt is not a redirect`. |
| `cast-settings` | Cast Settings pane, views `selection  request  response  options`: decoded selection with `[ Edit decoded ] [ Transmute… ] [ Copy decoded ]`; request parts (Query, Cookies, Headers, Points); response facts (Status, Set-Cookie, Redirect, Title); options (HTTP/1.1 │ HTTP/2, Follow redirects). | built | R `tools/cast_settings/render.rs:40`; model `tools/cast_settings/mod.rs:796-1159`; H `tools/recast/settings.rs:197-273` | `cast_settings > recast` | `cast_settings.toggle` `shift+f7` / `f19`; `[ Cast Settings ]`; views `1`–`4`, `h`/`l` | Placement: third column from 182 cells, else under the response (min 9 rows), else covers the response while focused. Too short: `Make room · drag the splitter or Shift+F11`. Empty `Nothing selected · select bytes in the request or response, or open the request view`; `No request here yet · Ctrl+N opens an item`; `Waiting for the response…`; `The last cast failed · …`; `No response yet · cast the request`; `decoding…`; `Too large to decode here · … [ Send to Transmuter ]`. |
| `dlg-cast-edit-decoded` | `Edit decoded`: `encodes back through …`, `[ Apply ] [ Cancel ]`. | built | R `tools/cast_settings/render.rs:444`; H `tools/recast/settings.rs:716` | `text_input > cast_settings > recast` | `cast_settings.edit_decoded` `e` | Refusals e.g. `Decoded value is over 4 KiB · use Transmuter`. |
| `dlg-cast-transmute` | `Transmute selection` picker: filter field, chain steps, operation list, preview, `[ Copy result ] [ Open in Transmuter ] [ Cancel ] / [ Apply ]`. | built | R `tools/cast_settings/render.rs:515` | same | `cast_settings.transmute` `t`; editor menu | `pick an operation`, `no operation matches`, `previewing…`. |
| `recast-classic` | Classic layout: tab strip row, target bar row, bordered panes, no action bar, no bench, no groups UI. | classic-only | `tools/recast/render.rs:596`, `:685`, `:851`, `:1459` | as lens | classic shell | Whether groups are reachable at all in classic is unclear. |

## 8. Ritual (bench)

Tool: R `tools/ritual/mod.rs:2899` → `tools/ritual/render.rs:156`; H
`mod.rs:2873` (inputs `:1478`, form `:1616`, points `:1728`, results
`:1779`, commands `:2028`).

| id | Purpose | Status | Source | Context | Reach | States and notes |
|---|---|---|---|---|---|---|
| `ritual-positions` | Template editor with `§` positions, positions list (`Attack ‹ type ›`, `[Add §] [Clear §] [Auto §]`), target row. | built | `tools/ritual/render.rs:681`, `:781` | `editor > ritual`; `list > ritual` | `ritual.send_to` `ctrl+i` / `alt+i` from any message (selection becomes a position); Go ▸ `Ritual, new item` (`i`); `ritual.show_positions`; `ritual.add_point` `ctrl+shift+a` / `alt+a` | Empty `No attack yet / {ritual.send_to} on any message sends it here…` (`mod.rs:151-212`); `No positions yet / Select text in the template / and press {ritual.add_point} / or {ritual.auto_points}…` (`render.rs:869`). |
| `ritual-payloads` | Payloads form: set `‹ k of n ›`, Type (Simple list, Wordlist file, Numbers, Case modification, Character blocks, Null payloads, Oracle payloads), processing rules. | built | R `tools/ritual/render.rs:923`; rows `tools/ritual/form.rs`, `setup.rs:62-68` | `list > ritual`; `text_input > ritual` | `ritual.show_payloads`; `ritual.view_next/prev` | `Checking the file…`; inline field errors (`form.rs:911-993`). Oracle payloads need Oracle on. |
| `ritual-options` | Options form: Concurrency, delay, Timeout, Retries, Redirects, Grep match / extract. | built | `tools/ritual/form.rs:508-606` | same | `ritual.show_options` | |
| `ritual-results` | Results table with progress bar, filter chips `2xx 3xx 4xx 5xx error match hits clear`, sortable headers, request/response viewers. | built | R `tools/ritual/render.rs:1174`, chips `:1415`; `tools/ritual/results.rs` | `list > results > ritual`; `editor > ritual` | `ritual.show_results`; starts showing when an attack runs | `No results yet / {ritual.start} starts the attack`, `Not started / why`, `Waiting for the first response`, `Confirm the target to start`, `No matching results / N hidden · {ritual.filter.clear} clears filters` (`render.rs:1220-1250`); viewer `Loading…` / `Select a result` / `✗ err`. Toast `Ritual #N table full · later results are only in history`. |
| `ritual-view-strip` | ` Positions Payloads Options Results N ` plus state text and `▶ Start` / `⏸ Pause` / `▶ Resume` / `■ Cancel`. | built | `tools/ritual/render.rs:524` | n/a | `ritual.start` `ctrl+enter` / `f4`; `ritual.pause` `ctrl+shift+m` / `alt+p`; `ritual.cancel` `ctrl+shift+k` / `alt+k` | The buttons drop entirely when they do not fit (`render.rs:629`). |
| `dlg-ritual-start` | `Replace N results?` (Start attack); `Attack a host out of scope?`; `Close tab?` (`Ritual #N is attacking · closing cancels it` / `has N results · they are lost`). | built | `tools/ritual/mod.rs:701`, `:676`, `:1409` | dialog | start / close | Toasts `Set the target first · Enter sets it`, `Add a § first · {ritual.add_point} adds one`, `Attack not started · nothing sent`. |
| `ritual-menu` | Template menu (Add §, Clear §, Auto §, Auto § incl. headers, Start, editor entries); results menu (Send to Recast/Ritual, Comparer, Copy payload, Show Oracle interactions, Copy as, Pause/Resume, Cancel); tab menu. | built | `tools/ritual/mod.rs:2747`, `:2215`, `:2737` | `menu` | right click / `alt+m` | |

## 9. Transmuter and Comparer (bench)

| id | Purpose | Status | Source | Context | Reach | States and notes |
|---|---|---|---|---|---|---|
| `transmuter` | Stack of up to 10 panels (`Input`, `Output 1..9`), each with view chips Text / Hex / JWT, `Decode as ▾` `Encode as ▾` `Hash with ▾` `Smart decode`. | built | R `tools/transmuter/render.rs:206`, bar `:86`; H `tools/transmuter/mod.rs:953` | `editor > transmuter` | `transmuter.send_to` `ctrl+shift+t` / `alt+shift+d`; Go ▸ `Transmuter` (`u`); `tab.select.7` | `Nothing to decode yet / Type or paste text here`; `No output yet / Pick a transform in the panel above` (`mod.rs:75-79`); `This transform failed / reason / Pick another one…`, `Waiting for the step above`, `Working on N`, `Empty result` (`render.rs:165-201`). `▲ N more above` / `▼ N more below`. Clear has no confirm. |
| `transmuter-menu` | Picker menus (transform families) and panel menu (Decode/Encode/Hash ▸, Smart decode, View ▸, Remove transform, Send to the input, edit rows, Clear Transmuter). | built | `tools/transmuter/mod.rs:1012`, `:1052` | `menu` | `transmuter.decode_as` `ctrl+shift+k` / `alt+d`, `encode_as` `ctrl+shift+e` / `alt+e`, `hash` `ctrl+shift+h` / `alt+h`; chip click | |
| `comparer` | Two item lists, top bar (`Compare:` words │ bytes, `◂ n/N ▸`, Text │ Hex), two diff panes. | built | R `tools/comparer/render.rs:517`, lists `:340`, diffs `:439`; H `tools/comparer/mod.rs:835` | `list > comparer`; `editor > comparer` | `comparer.send_to` / `comparer.send_response_to` (menus, Space ▸ Act `d`); Go ▸ `Comparer` (`c`); `tab.select.8` | `Nothing to compare yet / Use Send to Comparer on two messages / Or paste text here`; `No comparison yet / Pick item 1 and item 2 above` (`mod.rs:77-101`); `Comparing… #a and #b · mode`; `Not compared / reason / Compare bytes, or smaller items` (`render.rs:479-508`). Toasts `Needs two items · Send to Comparer adds one`, `Items are identical`. Clear has no confirm. |
| `comparer-menu` | List menu (Compare words/bytes, Swap, Remove item, Clear); diff menu (Next/Previous diff, text/hex, Copy, sends, wrap). | built | `tools/comparer/mod.rs:879`, `:910` | `menu` | right click | |

## 10. Map lens (Target)

Tool: H `tools/target/mod.rs:3863 handle_with`; surface dispatch
`tools/target/surface_ops.rs:494`; card dispatch
`tools/target/card_ops.rs:414`. Under lens the **surface tree + card**
replace the classic Site map, Services and Graph views
(`surface_ops.rs:49 surface_on`, `surface_render.rs:1144 shown`).

| id | Purpose | Status | Source | Context | Reach | States and notes |
|---|---|---|---|---|---|---|
| `map-surface` | Map › surface: one tree of host › service › path, scope marks, minimap, filter in the context line (placeholder `host, port, path, method`). | built | R `tools/target/surface_render.rs:216` (tree `:277`); H `surface_ops.rs:494`, filter keys `:596` | `map_tree > list > sitemap > services > target` (`text_input >` while filtering) | `lens.map` (Go `m`); `tab.select.5`; switcher `surface` | Empty `No hosts yet / Browse through {proxy.listener} / or import an nmap scan with {target.services.import} / Hosts, services and paths appear here` (`:329`). Loading `Loading the map…` (`:323`). Error `Map unavailable / <err> / <key> try again` (`:310`). `Nothing is in scope / Add a rule: {target.scope.include}` (`:355`). `No matching rows / N hosts hidden by the filter` (`:368`). `Map full · showing the first 200 000 items` (`:556`). |
| `map-card` | Card for the selected node: Requests / Findings / Services / Facts / Next sections, breadcrumb, back/forward. Beside the tree from 100 columns; under 100 a peek (`v`) or opened over the body (Enter). Rows open a request preview / exchange or run a Next action. | partly: `Act::Import` does nothing (`card_ops.rs:270`); `Act::Job` opens the Jobs lens, not the job (`:269`) | R `tools/target/card_render.rs:104`, peek `:763`, preview `:710`, exchange `:917`; model `tools/target/card.rs:286`; H `card_ops.rs:414` | `map_card > list > target`; exchange `editor > map_card > list > target` | `map.peek` `v`; Enter; click (action rows fire on one click, node rows on the second) ; `map.back` / `map.forward` (no chord); `map.show_in_traffic` `t` | `Nothing selected / Select a host, service or path` (`card_render.rs:126`); `Loading…` (`:321`); `This card could not be read` + retry (`:518`); preview `Cannot show #N`, `Loading #N…`, `No request here`; `Only the request was recorded`; toasts `Loading the card · press again when it shows`, `The card changed · click the row again`, `Nothing to go back to` (`card_ops.rs:26-34`). |
| `map-menu` | Row menu: pivots, Include / Exclude / Remove from scope…, Undo, Run ▸, Show these requests in Traffic, Copy URL / address, Expand everything below, Collapse the whole map, Show discovered URLs. | built | `tools/target/surface_ops.rs:942` | `menu` | right click / `alt+m`; `.` | `r` with nothing scanned: `Run needs a scanned service · scan or import this host first`. |
| `map-scope` | Map › scope: rule list with toolbar `+ Include  + Exclude  Edit  Remove  Import…  Export…`. | built | R `tools/target/render.rs:1332` | `list > scope > target` | switcher `scope`; `target.show_scope` | Empty `No scope rules · everything counts as in scope / {target.rule.add_include} adds an include rule / Or use Add to scope in Site map` (`mod.rs:261`). Notes `None · everything not excluded is in scope`, `! All disabled…`. |
| `dlg-scope-rule` | `Add/Edit include/exclude rule` form: Protocol, Host, Port, Path, Comment. | built | `tools/target/scope.rs:254`, `:329` | `text_input > target` | `a` / `e` / `f2` / Enter in scope | Own form widget; warns when Host means every host. |
| `dlg-scope-confirm` | `Start the target scope?` (first include); `Remove scope rule?` / `Remove N scope rules?`; `Also put <name> in scope?` (`[ Add both ] [ Address only ]`). | built | `tools/target/mod.rs:1566`, `:1841`, `:1868`, `:1695` | dialog | scope actions | |
| `dlg-path-prompt` | Path field with Tab completion: `Import scope rules`, `Export scope rules`, `Import scan…`, `Choose a wordlist`. | built | `tools/target/scope.rs:696`, completion `:513` | `text_input > target` | Import… / Export… / `target.services.import` `i` / wordlist dialog | Errors `No file at…`, `Can't read…` (`scope.rs:567-597`). |
| `map-creds` | Map › creds: stored credentials (secrets in the OS keychain), toolbar `Check again  + Add  Edit  Test unlock  Delete`. | built | R `tools/target/render.rs:1487` | `list > credentials > target` | switcher `creds`; `target.show_credentials` | Empty `No credentials yet / {target.creds.add} adds one · secrets go to the OS keychain / …` (`mod.rs:293`). Keychain down: `! Keychain unavailable · no D-Bus session bus` and teaching lines (`creds.rs:604-645`); `+ Add stays off until a keychain answers`. Likely unavailable in the audit sandbox. |
| `dlg-cred-form` | `Add/Edit credential`: Label, Kind ‹›, User, Domain, Key file, Hosts, Secret (masked). | built | `tools/target/creds.rs:172`; R `render.rs:1700` | `text_input > target` | `a` / `f2` / Enter | `Saving to the keychain…`; `Secrets are never copied`. `Delete credential?` (`mod.rs:2589`). |
| `menu-run` | Run ▸ submenu of service actions (nmap scripts, ffuf, sslscan, nxc…): `! intrusive` tags, `<label> with ▸` credential submenus, disabled reasons `checking…`, `engine starting`, `no action matches this service`. | built | `tools/target/run.rs:271`, `:916` | `menu` | `target.run_action` `r`; Space ▸ Act `o`; card Next rows; Orchestrate pivots | Needs a scanned service and installed tools. |
| `dlg-run-confirm` | `Run <label>?` with the argv, `Edit command…` (`e`), `Wordlist…` (`w`), session toggle (`s`), live toggle (`l`), `Don't ask again…`; out of scope: `Out of scope · run <label>?` → `Run anyway`. | built | `tools/target/run.rs:1428`, `:1732` | dialog | any run | Intrusive runs default to Cancel. Localhost only in the audit. |
| `dlg-run-blocked` | Info dialogs: `<tool> is not installed` (install command, Copy); `Can't run <label>`; blocked credential (Add credential… / Open Credentials / Edit credential…); `<label> needs a wordlist` (Use this list / Choose file…). | built | `tools/target/run.rs:994`, `:1038`, `:1067`, `:1153` | dialog | run without tool / credential / wordlist | |
| `dlg-edit-command` | Edit command: one field per argv element, Reset row; note `Edited command (kept for this project)`. | built | `tools/target/args.rs`; R `render.rs:1929` | `text_input > target` | `e` in the run confirm | Edits are checked by a denylist; refusals appear as messages. |
| `dlg-nmap-scan` | `Scan with nmap`: Target field (from include rules), profile list; then the command review. | built | `tools/target/scan.rs:46`; R `render.rs:2062` | `text_input > target` | `target.services.scan` `n`; `Rescan host ▸` | `No include rule · add scope first, or type a target`; `Checking for nmap…`; root warning. Needs nmap. |
| `dlg-import-followup` | After an nmap import: `Already imported · <file>`; `<N URLs> on <origin> match no service` (Add as service / Skip); checklist `Add which origins as services?`. | built | `tools/target/mod.rs:1288`, `:2048`; `tools/target/origins.rs`; R `render.rs:2278` | dialog / own list | `target.services.import` `i` | |
| `dlg-batch` | `Run action on matching services…` pick menu (`Run on N shown · filter …`) and confirm `Run <label> on N services?`; Stop row. | built | `tools/target/batch.rs:768-902` | `menu` / dialog | `target.services.run_on_matching` (menu, palette); `target.services.stop_batch` `shift+s` | |
| `map-urls` | Discovered-URL table of a service (ffuf results): chips `2xx 3xx 401/403 5xx new`, group, sort, mark, replay. | **partly / suspect under lens** (see section 19, item 1) | R `tools/target/url_render.rs:185`; menu `url_actions.rs:509` | `service_urls > list > services > target` | card `URLs found` row; menu `Show discovered URLs`; classic: Enter on a service's `URLs` row | `URLs unavailable`, `Loading URLs…`, `No URLs yet · Run ▸ ffuf: common paths finds them · <key>`, `No URL matches · <key> clears filters` (`url_render.rs:266-294`). `Replay N selected URLs through hexe?` (`mod.rs:3209`). Needs ffuf results. |
| `target-sitemap-classic` | Classic Site map: tree, Contents table, Request, Response; filter bar with chips `in scope  hide 404  hide static  clear`; strip ` Site map / Services N / Scope N / Credentials N / Graph `. | classic-only | R `tools/target/render.rs:199`, tree `:550`, bar `:765`, strip `:305-389` | `list > sitemap > target` | classic shell | `Site map unavailable`, `Loading site map…`, `No hosts yet / Browse through {proxy.listener} / Hosts and paths appear here`, `No matching items / N hosts hidden by the filter`. |
| `target-services-classic` | Classic Services tree + detail with chips `open closed filtered in scope clear`, `[Scan with nmap…] [Import scan…]`. | classic-only; partly: `Job runs` and `Findings` groups say `Not listed here yet · see Tools` / `… see Findings` (`services/mod.rs:64-75`) | R `tools/target/services/render.rs:133`; menus `services/menu.rs:37-247` | `list > services > target` | classic shell | `Services unavailable`, `Loading services…`, `No scanned hosts yet / Hosts, ports and banners appear here / nmap -sV -oX scan.xml <targets>`, `No matching hosts`. The service / host / view menus (Run ▸, Rescan host ▸, Send example request to Recast, Replay ffuf hits…, Create finding from TLS/SMB result) are also what `r` opens under lens. |
| `target-graph-classic` | Target › Graph view: breadcrumb, neighbour groups with counts, enrichment; 3 columns from 120. | classic-only (under lens ShowGraph opens the card) | R `tools/target/graph.rs:545`; H `:352` | `list > target` | classic strip `Graph`; `ShowGraphNode` pivot | `Graph unavailable`, `Loading…`, `No hosts yet — capture traffic first…`, `No related nodes… Esc / ← goes back` (`graph.rs:845-939`). |

## 11. Findings lens

| id | Purpose | Status | Source | Context | Reach | States and notes |
|---|---|---|---|---|---|---|
| `findings` | Findings list with severity/status chips and sortable headers, detail rows (Title, Status, Severity, CVSS + metric pickers, Assets, References, Tags, Description / Risk / Remediation, Evidence, possible duplicates), viewer (Markdown text or pinned request/response). | built | R `tools/findings/render.rs:34` (list `:367`, detail `:594`, viewer `:1179`); H `tools/findings/mod.rs:2212`; rows `detail.rs:56` | `list > finding_list > findings`; `list > finding_detail > findings`; `editor > findings`; `text_input >` in a field | `findings.show` `alt+shift+f`; Go `f`; `findings.create_from` `ctrl+shift+b` / `alt+f` from any request (does not switch tools); `findings.new` `n` / `ctrl+n` | `No findings yet / Right-click a request… / › Create finding ({findings.create_from})` (`mod.rs:110`); `No matching findings`; `Loading findings…`; `Loading finding…`; `No finding selected`; `Nothing open`; `Loading evidence…`. Stacks below 80 columns (deck with clickable titles). |
| `findings-menu` | List menu (New, Set status ▸, Set severity ▸, Delete…, Clear filters, Export…, Import…); detail menu (Edit or open, Remove, Merge evidence into F-n…); viewer menu; status menu; duplicates menu; header sort menu. | built | `tools/findings/mod.rs:2931`, `:2996`, `:3048`, `:1987`, `:1416`, `:2968` | `menu` | right click; `s` status menu | |
| `dlg-findings-confirm` | `Delete F-n?`; `Remove this evidence?`; `Delete F-n now?` (after merge); `Replace <file>?`. | built | `tools/findings/mod.rs:2383`, `:1644`, `:1827`, `:2849` | dialog | `delete`, `m`, export | |
| `dlg-findings-transfer` | Export / Import modal: Format (Markdown, Markdown folder, JSON), Scope (All / Filtered / Selected), Statuses, Bytes, Redact, Path. | built | `tools/findings/transfer.rs:233`, R `:639` | `text_input > …findings` | `findings.export` / `findings.import` (no chord; menu, palette) | Own form widget. |

## 12. Signals lens (Oracle, Canary)

| id | Purpose | Status | Source | Context | Reach | States and notes |
|---|---|---|---|---|---|---|
| `signals-oracle` | Oracle (OAST): status line with `[Poll now]` / `[Retry now]` / `[Start new client]`, `[ Copy new ]` payload bar (height ≥ 22), interactions table with `N new ↓` badge, detail request/response. | built | R `tools/oracle/render.rs:160`; H `tools/oracle/mod.rs:605` | `list > interactions > oracle`; `editor > oracle` | `lens.signals` (Go `s`); `oast.show` `ctrl+shift+o` / `alt+shift+c`; status chip | **Off state** (the audit must stay here: no public backend): `Oracle is off / Turn it on in Settings › Oracle…` + config snippet (`render.rs:1442`); chain is just `oracle`. Others: `… connecting`, `✓ polling…`, `✗ unreachable`, `✗ stopped`; `Interactions unavailable`, `Connecting to <server>…`, `Oracle server unreachable`, `Oracle stopped`, `No matching interactions`, `No interactions yet` (`:884`). |
| `signals-oracle-payloads` | Payload list with notes; `Custom data:` / `Note:` inline field. | built | `tools/oracle/render.rs:1243`, `:1283` | `list > payloads > oracle` (`text_input >`) | `oast.show_payloads` `shift+p`; inner switch | `No payloads yet`, `Payloads unavailable`. Needs a backend. |
| `dlg-oracle` | `Turn on Oracle?` consent; `Start a new Oracle client?` | built | `tools/oracle/mod.rs:885`, `:860` | dialog | first use; `oast.new_client` | Do not confirm against a public server in the audit. |
| `signals-canary` | Canary: Canaries list, Forms toggle strip (digits), Hits table, Hit detail. | partly: `canary.hit.open` only shows the message and toasts `Hit in <src> transaction #N` (`The cross-tool pivot is a follow-up`, `tools/canary/mod.rs:425`) | R `tools/canary/render.rs:68`; H `tools/canary/mod.rs:793` | `list > canary_list > canary`; `canary_forms > canary`; `list > canary_hits > canary`; `editor > canary` | switcher `canary`; `canary.show` `ctrl+shift+m` / `alt+shift+m` | `No canaries yet…`, `Select a canary to see its match forms`, `No hits yet…`, `No hit selected`. Inline field `New canary label` / `Rename canary` / `Form chain (e.g. base64 -> hex)` (`mod.rs:161`). `Delete canary <id>?` (`:387`). A hard-coded key label `ctrl+shift+.` at `mod.rs:106`. |

## 13. Jobs lens (Tools, Scanner, browser)

| id | Purpose | Status | Source | Context | Reach | States and notes |
|---|---|---|---|---|---|---|
| `jobs` | Jobs › tools: jobs table and a lower pane with ` Output ` / ` Results ` tabs. | built | R `tools/jobs/render.rs:48` (table `:266`, lower `:611`); H `tools/jobs/mod.rs:1277` | `list > jobs`; `jobs` | `lens.jobs` (Go `j`); `jobs.show` `ctrl+shift+j` / `alt+shift+j` | `No jobs yet / {jobs.new} runs nmap, ffuf or subfinder…` (`mod.rs:87`); `No job selected…`; `Loading output…`, `No output yet`, `No output`; `Loading results…`, `No results`. A hard-coded key label `enter` at `mod.rs:109`. |
| `dlg-jobs-new` | `Run a tool` form: tool chips, Target, Wordlist (ffuf); then `Run <label>?` command review; `Run <label> again?`; `Cancel job N?`. | built | form `tools/jobs/form.rs`, R `render.rs:1254`; dialogs `mod.rs:1096`, `:1399`, `:883` | `text_input > jobs` | `jobs.new` `n`; `jobs.rerun` `r`; `jobs.cancel` `delete` | Cancel is the default when out of scope. Localhost only in the audit. |
| `jobs-menu` | Run a tool…, Cancel job, Run job again…, Show job results ✓, Show job output ✓, Copy job command, Wrap job output ✓. | built | `tools/jobs/mod.rs:1338` | `menu` | right click | |
| `jobs-browser` | HEXE's managed browser: status strip with ` Close ` and a refused-hosts button; `Open HEXE's browser` plan confirm (argv); `Reset HEXE's browser profile?`; refused-hosts menu (`No host refused yet`, add to scope, Sort). | built | `tools/jobs/browser.rs:296-411`; strip `render.rs:459` | dialog / `menu` | `browser.launch`, `browser.close`, `browser.reset_profile`, `browser.show`, `browser.refused_hosts` (palette only, no chords) | Needs Chromium installed. Launching one in the audit is local, but confirm with the coordinator first. |
| `scans` | Jobs › scans = Scanner: Scan tasks (`# Check Point Requests Issues State`), Issues, Issue detail viewer with evidence overlay; result cards (`Scan refused`, `Inconclusive`, `Not applicable`, `Cancelled…`, `Interrupted`). | built | R `tools/scanner/mod.rs:1498` → `tools/scanner/render.rs:121` (tasks `:404`, issues `:673`, detail `:811`); H `mod.rs:1414` | `list > scanner`; `editor > scanner` | switcher `scans`; `scanner.show` `ctrl+shift+s` / `alt+shift+s` | `No scans yet / Reveal points: {insertion.toggle} / then pick a check`; `No issues yet / Matched checks show here…`; `No issue selected` (`mod.rs:87-110`). `Issue rows are not kept after a restart`. Needs a scan result (insertion mode or Quick Cast against the demo shop). |
| `scans-menu` | Task menu (Open, Rerun, Rerun with changes…, Cancel, Clear finished, Open in Traffic, Go to the scan it reran); issue menu (Open, Create finding, Send to Recast). | built | `tools/scanner/mod.rs:1336` | `menu` | right click; `r`, `shift+r`, `t`, `x`, `delete` | Clear finished: no confirm, no toast. |
| `dlg-scan-rerun` | ` Rerun scan ` form: Check / Point / Recipe dropdowns, Max requests, Calibrate, Shared cookies, Target → `[ Run ] [ Run as it was ] [ Cancel ]`. | built | R `tools/scanner/form_render.rs:37`; H `tools/scanner/form.rs:662` | `text_input` | `scanner.rerun_edit` `shift+r` | Own form. `loading…`; `Rerun scan · the window is too small`. |
| `dlg-scan-cancel` | `Cancel scan “name”?` | built | `tools/scanner/mod.rs:878` | dialog | `scanner.cancel` `delete` | |

## 14. Apprentice

Do not start it against a real model in the audit; the Off / Unavailable
states and the lens's empty views are what can be captured.

| id | Purpose | Status | Source | Context | Reach | States and notes |
|---|---|---|---|---|---|---|
| `ovl-apprentice` | Apprentice window: framed overlay bottom-right (68×≤20 from 100 columns), a bottom sheet under 100. Shows server/driver state, handoff cards (Recipe, Note, Send, Check, Refusal, Task, Memory proposal) with buttons, and the prompt line. | built | R `apprentice/render.rs:152` (states `:1520-1640`, placement `:65-90`); H `apprentice/app_window.rs:417`, global commands `:183`; cards `apprentice/cards.rs:295` | `apprentice`; prompt `apprentice_prompt > text_input > apprentice` | `apprentice.toggle` `ctrl+shift+a` / `alt+shift+a`; status chip; `apprentice.halt` `shift+f9` / `f21` | States: `Apprentice unavailable.` (`No project is open`) + Retry; `Apprentice is off.` + how to start; `Halted at <t> · N pending sends denied`; `Listening on <addr> · <tier>`; `N MCP clients connected · waiting for its first call`. Prompt placeholder `ask the Apprentice…`; disabled reasons; `answering… · <key> stops`. Copy says `Tier 2 … is started from the palette only` while Settings also has a Tier 2 button. |
| `menu-apprentice-about` | Attach selection / Attach the request only / Attach nothing. | built | `apprentice/app_window.rs:1097` | `menu` | about line click; `apprentice.about_menu` | |
| `dlg-apprentice` | `Remote model endpoint` consent; `Observe through a remote model`; `Request · <METHOD> <url>` (read-only request view, `apprentice/request_view.rs`); `Leaving denies N pending request(s)` (Stay default); `Import recipe`; `Delete finished handoffs`; `Delete the task`; `Start a new main thread`; `Wipe Apprentice memory`; lens: `Revert the memory file`, `Delete the memory file`. | built | `apprentice/app_window.rs:987`, `:1079`, `:1409`, `:1441`, `:1505`, `:1529`, `:1628`, `:1643`, `:1659`; `tools/apprentice/mod.rs:889-924` | dialog | card buttons, palette | Most need a running server. `apprentice.start_tier2` from the palette starts Tier 2 without a confirm (`app_window.rs:698`); only the Settings button asks. |
| `apprentice-lens` | Apprentice lens, five views: inbox (handoffs + detail / peek), thread (conversation, thread strip), activity (tool-call log, filter), cage (dropped requests), memory (files, versions, proposals). | built | R `tools/apprentice/render.rs:251` (inbox `:897`, thread `:1218`, activity `:1419`, cage `:1670`, memory `:758`, detail `:1722`); H `tools/apprentice/mod.rs:1333` | `apprentice_inbox > list > apprentice`; detail `apprentice_inbox > apprentice`; filter `text_input > …` | `apprentice.show` (Go `a`; rail; no chord); `apprentice.zoom` `z` / `alt+z` from the window; `apprentice.view.*`; `apprentice.view_next/prev` | `No handoffs yet / Recipes, notes and requests… / <key> opens the window.`; `No conversation yet`; `No tool calls yet` / `No tool call matches the filter`; `Nothing dropped yet…`; `No project is open`, `Memory is off`, `No memory yet`, `Cannot read it · <e>`; `Nothing selected`. Reachability under the classic shell is unknown. |

## 15. Settings

| id | Purpose | Status | Source | Context | Reach | States and notes |
|---|---|---|---|---|---|---|
| `settings` | Two panes: Sections │ `Settings · <Section>` with a footer (doc, default, restore). 23 sections (`config/schema.rs:62-86`): Problems (only while problems exist), Proxy, Browser, Display, Mouse, Clipboard, Editors, Render, Oracle, Apprentice, Scanner, Jobs, Findings, Target, Wordlists, Startup, Tutorial, Logging, Tools, Actions, Project, Keymap, Files. Field kinds: Bool, Enum, Int, Float, Str, Path, Secret (reveal 30 s), AutoOrInt. Every change is written to `config.toml` at once. | partly: Editors, Tools, Actions, Project are read-only; `settings.open_file` only copies the path (`tools/settings/actions.rs:71-73`) | R `tools/settings/render.rs:425`, footer `:1523`; H `tools/settings/mod.rs:2456`; model `tools/settings/model.rs` | `list > settings_sections > settings`; `list > settings_fields > settings`; `text_input > settings_fields > settings` | `settings.show` (no chord: Go `e`, Space ▸ App `,`); `settings.show_for_tool`; section letters; `/` find | Error banner `✗ <error>` + `The last good settings stay active` / `The built-in defaults are in use`; `The file does not parse, so hexe will not rewrite it.` (`render.rs:686-750`). Toasts `Read-only here · {settings.open_file} copies the path`, `Not saved · <file> changed meanwhile`, `Not saved · <reason>`, `Saved · applies on next start`, `Nothing to undo`. Empty sections: `No wordlists yet`, `No custom tools`, `No actions of yours`, `No project settings / …`, `No config loaded yet`. Under 80 columns the panes become a deck. |
| `settings-keymap` | Keymap section: context picker `‹ ctx ›`, search, binding rows grouped `Bound here / From Global / Not bound / In other contexts`; capture panel (`Press the new key · Esc cancels` → `Got X · the terminal sent Y` → `[ Bind ] [ Bind, unbind it ] [ Other key ] [ Cancel ]`) with conflict lines. | built | `tools/settings/keys_render.rs` (panel `:566`, conflicts `:720-806`), `keys_ui.rs`, `keys.rs` | as settings; capture bypasses the keymap | section letter `y`; Enter on a binding | `Default keys · no keymap.toml yet, your first change creates it`; `Nothing bound in this context`; `No matching actions · Esc clears the search`. Capturing writes `keymap.toml` in the instance's own config dir. |
| `settings-menu` | Row menu (Edit, Toggle, Reset to default, Show/Hide, Copy value, Copy setting key, Copy config.toml path, Undo); value menu (every choice with its doc; unavailable ones disabled with the reason); keymap row menu (Change key…, Add key…, Remove key, Reset to default, Copy keys, Copy action id). | built | `tools/settings/mod.rs:2858`, `:2379`; `keys_ui.rs:840-868` | `menu` | right click; Enter on an Enum | |
| `dlg-settings-guard` | Guard dialogs (Cancel default): `Listen on <addr>?`, `Stop verifying upstream certificates?`, `Skip Oracle certificate checks?`, `Use plain http for Oracle?`, `Let the built-in model leave this machine?`, `Let the observer upload traffic in the background?`, `Let ratatui-image change tmux?`; `Remove the API key?`; `Start the Apprentice at Tier 2?`. | built | `tools/settings/mod.rs:3057-3127`; `api_key.rs:141`; `model_setup.rs:165` | dialog | changing a risky setting | Cancel them all in the audit. Dialog copy has literal key words (`Tab, Enter <verb> · Esc cancels`, `mod.rs:3119`). |
| `settings-apprentice-setup` | Apprentice section extras: API key row (`not set · set the model endpoint first`, `set`, `checking…`), `[ Test connection ]` (`testing the connection…`, `✓ … answers · N models`, `✗ <why>`), model buttons, Start / Stop buttons. | built | `tools/settings/api_key.rs:56-69`; `model_setup.rs:34-100` | as settings | section letter `a` | Do not test a real endpoint. |

## 16. Extensions and Dashboard

| id | Purpose | Status | Source | Context | Reach | States and notes |
|---|---|---|---|---|---|---|
| `extensions` | Plugin list + Details / Activity pane; load, enable, disable, reload, unload. | built | R `tools/extensions/render.rs:18`; H `tools/extensions/mod.rs:389`; menu `:412` | `list > extensions`; `extensions` | `extensions.show` (Go `x`; Space ▸ App `e`) | `No plugins loaded / {extensions.load} loads plugins / …` (`mod.rs:50`); fault `fault: <msg>` with `✖`. Unload has no confirm. No context line of its own. |
| `dashboard` | "Tasks" and "Event log" panes. | **stub**: two placeholder panes that only ever show their static empty text (`tools/dashboard.rs:7-27`; default `render_placeholder_pane` in `tools/mod.rs`) | `tools/dashboard.rs` | `list` | Space ▸ App `event log` (lens); lens menu `Go to Dashboard`; `tab.select.1` | `No tasks yet / Scans, attacks and tool runs report here`; `Welcome to hexe / {proxy.status} / CA certificate: … / … lists every action · … shows keys / Hold Shift to use your terminal's own selection`. Nothing feeds it. |

## 17. Editor, render view, external editor

| id | Purpose | Status | Source | Context | Reach | States and notes |
|---|---|---|---|---|---|---|
| `editor-widget` | The message editor used by every request/response pane: byte-exact text with highlighting, `\xNN` escapes, hex view for binary, selection (drag, double/triple click, expand/shrink), line numbers, wrap, overlays; status (caret, selection, caveat) in the border (classic) or the status line (lens). | built | `editor/mod.rs`, `editor/render.rs`, `editor/handle.rs:171`, `editor/status.rs`; status placement `tools/border.rs:50-114` | `editor > <tool>` | focus any message pane | Read-only variants refuse edits with a toast. Editor find: no binding found in code (`docs/ux/keybindings.md` mentions `alt+/` and `f3`); check in app. |
| `render-view` | Render mode of a response (Proxy history, Recast, Oracle): `Raw | Render` chips; renderers image, svg, svg.source, html.chromium (feature), html.text, html.source, pdf.* (features), pdf.text, decoded body; text selection in rendered text; link actions. | built (pixel renderers need a graphics protocol; chromium/pdf need build features) | R `render_view/draw.rs:304`, chips `:55`, `:89`; H `render_view/mod.rs:649`; select `render_view/select.rs`; images `render_view/image/` | scroll keys hard-coded (`render_view/mod.rs:317`) | `render.toggle` `ctrl+shift+e` / `alt+r`; `render.cycle` `alt+n` / `f6`; chips; menu | `Render unavailable / Waiting for the engine to start` (`draw.rs:329`); `<spinner> Rendering with <name>… Ns / Ms` (`:340`); `✗ <message>` + `{render.cycle} tries another renderer` (`:375`); notes `⚠ …`, `N requests blocked`. Toasts `Only <r> can show <cat> here`, `<r> is the only renderer in this build`. Under tmux pictures fall back to half blocks. |
| `external-editor` | Hands the terminal to `$EDITOR` for the focused message, then applies the edit. hexe draws nothing while the editor runs. | built | `external_editor.rs:13-212`; `app.rs:4095`, `:4190` | n/a | `editor.external` `ctrl+e` | Toasts `No message editor focused`, `No external editor configured · see CONFIG.md`, `Applied edit from <editor>…`, `No changes`, `Cannot hand over the terminal`, `Edited file over N MiB · discarded`. In Settings `ctrl+e` is `settings.open_file` instead. |

## 18. Start, projects, onboarding, tutorial

| id | Purpose | Status | Source | Context | Reach | States and notes |
|---|---|---|---|---|---|---|
| `startup-prompt` | Start screen for `[startup] mode = "prompt"`: `hexe · HTTP EXploitation Engine`, the project picker, `Only test systems you own or are authorised to test`. | built | `startup.rs:60-127`; R `ui/mod.rs:408` | `palette` | start without `--project` / `--temp` / `--example` when mode is prompt | Esc with nothing typed or `ctrl+q` quits. |
| `ovl-projects` | Project picker: modes New project, Open project, Recent projects, Open a project (startup), Save project as; type to filter or name. | built | state/H `project_picker.rs:602`; R `ui/overlay.rs:1323` | `palette` | `app.project_new/open/recent/save_as` (no chords; palette, project label click, project menu) | `No other projects yet · New project… creates one`, `No matching projects · …`; disabled rows `Type a project name`, `Not a valid name`, `No data directory`; refusals (`project_picker.rs:189-202`) e.g. `<name> is open in another hexe · pid N`; `Checking…`. |
| `ovl-walkthrough` | First-run walkthrough, 4 steps: Authorized use (`[ I understand ]`), Trust the CA (per-platform tabs: Firefox, Chrome (Linux), Debian/Ubuntu, Fedora/Arch, macOS, Windows; `[ Copy … ]`), Proxy settings, Check (live proxy / browser / HTTPS status lines). | built | R `ui/onboarding.rs:304`; H `onboarding.rs:935`; `app.rs:3226` | bare `global` + hard-coded keys | first start (not `--temp`); `app.walkthrough` (palette; help row click) | Closing before acknowledging: `Walkthrough closed · it shows again next start`. Footer key hints are literal strings (`ui/onboarding.rs:319-327`). Max 84×26. |
| `ovl-terminal` | "Your terminal": list of 13 terminals plus `Also inside:` tmux / zellij / screen; `[ Use this ] [ Skip ]`. | built | R `ui/onboarding/terminal.rs:184`; H `onboarding/terminal.rs:306`, `terminal_app.rs:71` | `list` | first start after the statement; `terminal.choose` (palette; Settings › Display button; help row) | `HEXE thinks this is X. Is that right?` / `HEXE could not tell…`; `This sets: …`. Hidden below 60×16. Max 80×22. |
| `tut-question` | First-start card `Welcome to HEXE`: `How much help do you want?` → Full tutorial (10 min) / Live tips only / No tutorial. | built (lens only) | R `ui/live.rs:70-122`; H `tutorial/app_live.rs:604-690` | `tutorial` | first start, after "Your terminal" | Esc: `Asked again next start · Settings › Tutorial changes it`. |
| `tut-map` | Tutorial map card: chapter rows, `leads found N of 3`, Continue / Start over / Close. | built | R `ui/tutorial.rs:1140-1215` | `tutorial` | `tutorial.start` (Go `k`; Settings › Tutorial) | Lens only: `Tutorial: lens shell only · [ui] shell = "lens"`. Runs in the example project (`dlg-example-open`). |
| `tut-chapter` | A running chapter: the anchor lit, the rest dimmed, a callout with `[ Show me ] [ Take me back ] [ Next ] [ Back ] [ Skip ]`. Step kinds Look / Press / Do. Chapters (`assets/tutorial/chapters.toml`): look-around, traffic, getting-around, map, recast (sends), insertion-points, scan (sends), settings. | built | R `ui/tutorial.rs:56`, `:210`, callout `:813`, line `:886`, box `:954`, strip `:1040`; H `tutorial/app_tutorial.rs:1001`; model `tutorial/model.rs`, checks `tutorial/check.rs` | `tutorial >` the focused chain on Look steps | Continue on the map; `tutorial.next` `enter`; `tutorial.back/skip/show_me/take_back/leave` (buttons, palette) | Forms: strip when the screen is ≤ 16 rows; else a box up to 64 wide (52/44/36 beside an overlay); else one line; short words under 70 columns. `Not yet · <nudge>`. Toasts `Tutorial paused`, `<title> needs the example project · skipped`. |
| `tut-complete` | Last card `Tutorial complete`: leads sentence, key list, Keep exploring / Set up my browser / Open a project. | built | R `ui/tutorial.rs:1296` | `tutorial` | finish the last chapter | |
| `tut-practice` | Practice card: tasks redirect, account, group, recipe, decode, unseen with `[x]` and `[ Hint ]`; outside the example project it offers `[Open example project] [Close]`. | built | R `ui/live.rs:124-193`; `assets/tutorial/practice.toml` | `tutorial` | `tutorial.practice` (Go `b`; Settings › Tutorial) | |
| `tip-strip` | Live tip: 3-row strip above the status line with `[ OK ] [ Don't show again ]`. Tips: selection, scan-done, out-of-scope, rail-hidden, wrap, held, curl, dead-keys, apprentice-threads-memory, intrusive. | built | R `ui/live.rs:305`; `assets/tutorial/tips.toml`; `tutorial/app_live.rs` | `tip >` chain (no default key) | triggered by the matching moment | Takes 3 rows from the panes. `Tip hidden · Settings › Tutorial brings it back`. |
| `tour-box` | First-visit tour: a box (≤ 64 wide) on first visit to held, map, findings, signals, jobs, bench, ritual, recast, transmuter, apprentice. | built | R `ui/live.rs:425`; `assets/tutorial/tours.toml` | `tip >` chain | first visit of each place | Never modal. |
| `cli-errors` | Output outside the TUI: usage / argument errors (exit 2), `needs an interactive terminal (stdin and stdout must be a TTY)`, config errors, restart failures, and after a panic `hexe: crash report written to <path>` (terminal restored first). | built | `cli.rs:93-197`; `main.rs:84-450`; `terminal.rs:452-482` | n/a | bad flags, no TTY, panic | Flags: `--debug --log-dir --config-dir --data-dir --project --temp --example --list-projects --print-default-config -h -V`, subcommand `launch`. There is no in-app crash screen. |

---

## 19. Audit units

Every screen id is in exactly one group. "Owns" lists the files an auditor
of that group reads (and an implementer of its fixes edits); the file sets
are disjoint except where a note says "shared".

| # | Group | Screen ids | Owns (under `crates/hexe-tui/src/`) |
|---|---|---|---|
| 1 | **Shell chrome** | `shell-context-line`, `shell-exchange-line`, `shell-rail`, `shell-tab-bar`, `shell-status-bar`, `shell-mode-bar`, `shell-toast`, `shell-too-small`, `shell-hover` | `shell/context_line.rs`, `shell/exchange_line.rs`, `shell/rail.rs`, `shell/app_rail.rs`, `shell/levels.rs`, `shell/glyphs.rs`, `shell/mod.rs`, `ui/status_bar.rs`, `ui/tab_bar.rs`, `toast.rs` |
| 2 | **Quick menus, palette, help** | `ovl-go-menu`, `ovl-mode-menu`, `ovl-space-menu`, `ovl-prompt-line`, `ovl-palette`, `ovl-help`, `menu-lens`, `menu-view`, `menu-copy-as`, `mode-mark-rows`, `mode-resize`, `menu-marked` | `shell/quick_menu.rs`, `shell/app_quick.rs`, `ui/quick_menu.rs`, `palette.rs`, `help.rs`, `ui/help.rs`, `shell/lens.rs` |
| 3 | **Dialogs, context menu, verbs** | `dlg-widget`, `dlg-command-review`, `dlg-quit`, `dlg-config-broken`, `dlg-db-damaged`, `dlg-shell-default-note`, `ovl-context-menu`, `menu-pivot`, `menu-quick-cast`, `menu-hooks`, `dlg-pipe-output`, `dlg-variables` | `dialog.rs`, `ui/overlay.rs` (dialog part), `menu.rs`, `ui/menu.rs`, `verbs.rs`, `verbs/app.rs`, `hooks/app.rs`, `config/app_notice.rs`, `shell/default_note.rs` |
| 4 | **Traffic** | `traffic-proxy`, `traffic-filter`, `traffic-row-menu`, `dlg-history-delete`, `traffic-exchange`, `traffic-peek`, `view-brief`, `traffic-sockets`, `proxy-history-classic` | `tools/proxy/mod.rs`, `render.rs`, `table.rs`, `columns.rs`, `filter.rs`, `lens_list.rs`, `lens_render.rs`, `websockets.rs`, `actions.rs`, `tools/peek.rs`, `tools/brief.rs` |
| 5 | **Logger and Held** | `traffic-all`, `dlg-logger-clear`, `held`, `held-menu` | `tools/logger/*`, `tools/proxy/intercept.rs`, `tools/proxy/intercept_render.rs` |
| 6 | **Recast** | `recast`, `recast-action-bar`, `recast-target`, `recast-template`, `recast-attempts`, `recast-tabs`, `dlg-recast-close`, `dlg-recast-rename`, `dlg-recast-paste`, `recast-menu`, `recast-classic` | `tools/recast.rs`, `tools/recast/render.rs`, `bar.rs`, `input.rs`, `template.rs`, `vars.rs` |
| 7 | **Recast groups and Cast Settings** | `recast-group`, `dlg-recast-group`, `dlg-recast-group-confirm`, `dlg-recast-follow`, `cast-settings`, `dlg-cast-edit-decoded`, `dlg-cast-transmute` | `tools/recast/group.rs`, `group_actions.rs`, `settings.rs`, `tools/cast_settings/*` |
| 8 | **Ritual** | `ritual-positions`, `ritual-payloads`, `ritual-options`, `ritual-results`, `ritual-view-strip`, `dlg-ritual-start`, `ritual-menu` | `tools/ritual/*` |
| 9 | **Transmuter and Comparer** | `transmuter`, `transmuter-menu`, `comparer`, `comparer-menu` | `tools/transmuter/*`, `tools/comparer/*` |
| 10 | **Map: surface, card, classic views** | `map-surface`, `map-card`, `map-menu`, `map-urls`, `target-sitemap-classic`, `target-services-classic`, `target-graph-classic` | `tools/target/surface.rs`, `surface_render.rs`, `surface_ops.rs`, `card.rs`, `card_render.rs`, `card_ops.rs`, `tree.rs`, `graph.rs`, `services/*`, `url_actions.rs`, `change.rs`, `render.rs` (site map part) |
| 11 | **Map: scope, credentials, running tools** | `map-scope`, `dlg-scope-rule`, `dlg-scope-confirm`, `dlg-path-prompt`, `map-creds`, `dlg-cred-form`, `menu-run`, `dlg-run-confirm`, `dlg-run-blocked`, `dlg-edit-command`, `dlg-nmap-scan`, `dlg-import-followup`, `dlg-batch` | `tools/target/scope.rs`, `creds.rs`, `run.rs`, `args.rs`, `scan.rs`, `batch.rs`, `origins.rs`, `render.rs` (scope, creds, forms part), `mod.rs` (shared with group 10) |
| 12 | **Jobs and Scanner** | `jobs`, `dlg-jobs-new`, `jobs-menu`, `jobs-browser`, `scans`, `scans-menu`, `dlg-scan-rerun`, `dlg-scan-cancel`, `mode-insertion`, `menu-insertion-checks` | `tools/jobs/*`, `tools/scanner/*`, `tools/insertion/*` |
| 13 | **Findings** | `findings`, `findings-menu`, `dlg-findings-confirm`, `dlg-findings-transfer` | `tools/findings/*`, `tools/deck.rs` |
| 14 | **Signals** | `signals-oracle`, `signals-oracle-payloads`, `dlg-oracle`, `signals-canary` | `tools/oracle/*`, `tools/canary/*` |
| 15 | **Apprentice** | `ovl-apprentice`, `menu-apprentice-about`, `menu-apprentice-chip`, `dlg-apprentice`, `apprentice-lens` | `apprentice/*`, `tools/apprentice/*` |
| 16 | **Settings, Extensions, Dashboard** | `settings`, `settings-keymap`, `settings-menu`, `dlg-settings-guard`, `settings-apprentice-setup`, `extensions`, `dashboard` | `tools/settings/*`, `tools/extensions/*`, `tools/dashboard.rs` |
| 17 | **Start, projects, onboarding, tutorial** | `startup-prompt`, `ovl-projects`, `menu-project`, `dlg-switch-project`, `dlg-save-project-as`, `ovl-walkthrough`, `ovl-terminal`, `tut-question`, `tut-map`, `tut-chapter`, `tut-complete`, `tut-practice`, `tip-strip`, `tour-box`, `dlg-example-open`, `dlg-example-close`, `dlg-tutorial-reset`, `cli-errors` | `startup.rs`, `project_picker.rs`, `ui/overlay.rs` (picker part, `:1323`), `onboarding.rs`, `onboarding/*`, `ui/onboarding.rs`, `ui/onboarding/*`, `tutorial/*`, `ui/tutorial.rs`, `ui/live.rs`, `assets/tutorial/*.toml`, `cli.rs`, `main.rs` |
| 18 | **Editor, render view, external editor** | `editor-widget`, `render-view`, `external-editor` | `editor/*`, `render_view/*`, `external_editor.rs`, `tools/border.rs`, `clipboard.rs` |

Shared files (many groups depend on them; a change needs the
coordinator): `app.rs` (overlay routing, chain, global actions, menus,
dialog answers), `ui/mod.rs` (frame, too-small, hover, mode cues),
`tools/mod.rs` (`ToolView`, `PaneSet`, `pane_block`, placeholder pane,
split helpers), `hit.rs`, `action.rs`, `input.rs`, `keymap/*`,
`assets/keymap.default.toml`, `theme/*`, `ui/escape.rs`, `terminal/*`,
`config/*`, `engine/notice.rs`. Split ownership to watch:
`ui/overlay.rs` (groups 2 palette, 3 dialog, 17 picker),
`tools/target/mod.rs` and `tools/target/render.rs` (groups 10 and 11),
`tools/target/services/menu.rs` (group 10 owns it, group 11's Run ▸
lives in it), `shell/app_quick.rs` (group 2; holds the prompt line used
by group 3's pipe and variable verbs).

## 20. In docs or enums, no reachable path found (default lens shell)

1. **Classic Site map, Services view, Graph view** (`target-*-classic`):
   built, drawn only under `[ui] shell = "classic"`. Under lens the
   surface tree and card replace them
   (`tools/target/surface_ops.rs:49`, `:217-224`).
2. **Graph-node pivot under lens**: the pivot's "show in graph"
   (`AppRequest::ShowGraphNode`, `app.rs:3040`) sets `view = Graph`
   (`tools/target/mod.rs:5180`), which the lens does not draw. Probably
   nothing visible happens. Check in app.
3. **Discovered-URL table under lens** (`map-urls`): opening it switches
   the keymap chain and panes to the classic table
   (`surface_on()` false) while render still draws the surface
   (`surface_render.rs:1144` ignores the URL table). The table may be
   keyed but not drawn. Likely bug; check first.
4. **Dashboard** task list and event log: placeholder text only.
5. **Insertion multi-point scan**: marks exist, no runner
   (`tools/insertion/mod.rs:221-229`).
6. **Canary "open hit in its surface"**: toast only
   (`tools/canary/mod.rs:425`).
7. **Map card** `Act::Import` (no effect) and `Act::Job` (opens the lens,
   not the job) (`tools/target/card_ops.rs:269-270`).
8. **Settings › open config file in an external editor**: copies the path
   only.
9. **Cauldron** (`docs/ux/cauldron.md`): no tool, tab or action in
   `hexe-tui`; recipes surface only through Cast Settings' Transmute
   picker and the scan rerun form's Recipe field.
10. **Coven** (`docs/design/coven.md`): nothing in `hexe-tui`.
11. `docs/ux/workflows.md`, `docs/ux/panels.md`, `docs/ux/browser.md`:
    not checked against code beyond `jobs-browser`.
12. **Intercept rules / WebSocket intercept view**: no rules UI; WS
    intercept is two toggles in a menu.
13. **Toast history / event log**: none.
14. **In-app crash or error screen**: none; a panic restores the terminal
    and prints the crash report path.

## 21. Unsure: check in the running app

1. Items 2 and 3 of section 20 (Graph pivot, URL table under lens).
2. Which bench/place tools are reachable **under lens without the
   palette**: Dashboard (`event log`), Extensions, Comparer, Transmuter,
   and whether `tab.select.N` works under lens for all 9.
3. The palette's and the help overlay's **no-match state** and what a
   filtered-out section looks like.
4. Editor **find** (`alt+/`, `f3`): no binding or handler was found.
5. Whether every hard-coded form (scope rule, credential, nmap, job,
   export, rerun, group dialog, walkthrough) shows its keys in a footer
   (`keymap.md` section 7).
6. Whether a click can open a peek, mark a row in Mark rows, and open the
   pivot section without a right click (`keymap.md` section 8).
7. The lens context line's give-way at 80 columns for each lens, and
   whether a collapsed switcher still shows which view is active.
8. Recast under 100 columns: where the response goes, and how Cast
   Settings "covers the response while focused" looks.
9. Apprentice: what the window shows in the example project without a
   model (Off vs Unavailable), and whether the lens is reachable in
   classic.
10. Settings › Problems only appears with a broken config; reproduce with
    a deliberately broken `config.toml` in the instance's own config dir.
11. Credentials: keychain is probably unavailable in the audit
    environment, so only the unavailable state can be captured.
12. Oracle must stay Off; its other states cannot be captured without a
    backend.
13. First-start order (statement → Your terminal → tutorial question →
    CA steps) and what `--example` skips.
14. Whether `shift+f7`, `shift+f5`, `ctrl+f5`, `shift+f9`, `ctrl+f11`,
    `shift+f11` arrive under tmux (some terminals send `f17`–`f21`).
15. The one-time `dlg-shell-default-note`, `dlg-config-broken` and
    `dlg-db-damaged` need prepared state to appear.
16. The mouse-capture off switch (name and place in Settings › Mouse).
