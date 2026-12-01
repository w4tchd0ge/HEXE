# L5 — Mouse inventory (HEXE, main @ design-overhaul worktree)

Paths are relative to `crates/hexe-tui/src/` unless they start with `docs/` or `assets/`.
Push-site counts come from `scripts/l5_hits.py`, which counts non-test `HitMap::push` sites that name the variant inline. A push built across several lines can be missed. Point, PaneGutter and Tab are listed by hand.

## 0. Pipeline (where a mouse event goes)

| Stage | Where | Notes |
|---|---|---|
| Capture on | `terminal.rs:314` `EnableMouseCapture`; `:353` `?1003h` (any-motion) when `[mouse] hover`, else `:355` `?1003l ?1002h` (button+drag only) | Always on. There is **no runtime toggle or config key to release capture.** |
| Restore | `terminal.rs:437` `DisableMouseCapture` (Drop + panic hook) | ok |
| Translate | `input.rs:38` → `hit.rs:701 ClickTracker::translate` | Pure: event + last frame's HitMap → `Action` |
| Motion | `hit.rs:702` → `Action::PointerMoved{region: hover_at}` → `app.rs:2161 pointer_moved` | Coalesced. Repaints only when the hovered control changes (interaction.md §6 E5) |
| Left press | `hit.rs:728` count = `press()` (`:801`, same cell `max_distance=0`, same target, ≤`double_click_ms`, cycles 1→2→3→1) → target `press_action_for(count)`, else `Click`/`DoubleClick`/`TripleClick(MouseAt)` | Click-through: `app.rs:4739` focuses the pane, then `Handled::No` so the tool acts on the same press |
| Left drag | `hit.rs:741` `Drag{from,to}` (no threshold, resets multi-click) | `app.rs:4803`: when the **press** target is a gutter → `drag_gutter` (`:4882`); otherwise the tool gets it (editor selection) |
| Left release | `hit.rs:748`: a release on the same target as the press fires `release_action`; else `DragEnd` if it was dragging; else nothing | ReleaseButton, PaletteRow, MenuRow |
| Right press | `hit.rs:762` → `ContextMenuAt` (behind a backdrop it is re-targeted to what lies beneath) → `app.rs:4751` | Project label → project menu; Apprentice chip → chip menu; Tab/TabBar/None → nothing; anything else → `point_at` + `open_menu(Pointer)` |
| Middle press | `hit.rs:774` → `Label.middle` only | Everything else ignores it (interaction.md §6 "Ignored") |
| Wheel | `hit.rs:778` `Scroll{at,dir}`; target from `wheel_target` (`hit.rs:542`) | TabBar → `tab.next/prev`, ≤1 per 100 ms (`app.rs:4709`, `TAB_WHEEL_GAP` `app.rs:123`). A pane → `ToolView::scroll_pane` (`app.rs:4728`), **focus does not move**. Left/right → delta 0 (`tools/mod.rs:2170`) |
| Config | `assets/config.default.toml:94-102`, `config/settings.rs:337` | `double_click_ms` (50..2000, default 400), `scroll_lines` (1..100, default 3), `hover` (bool). Nothing else, so no `capture`, no `max_distance`, no wheel-acceleration key |

## 1. HitTarget variants (`hit.rs:46-128`)

| Variant | What | Pushed by (count · files · e.g.) | L-press | Double / triple | Right | Wheel | Drag | Hover | Fires on |
|---|---|---|---|---|---|---|---|---|---|
| `Button(Action)` | Non-destructive control | 179 · 45 files. Most: target/render ×14, recast/render ×10, ritual/render ×10, status_bar ×10 (`:1188` hints, `:1425` mode label, `:1447`, `:2230` run chip), jobs ×7, cast_form ×7, shell/rail ×7, context_line ×6 (`:293,:877-1345`), tab_bar `:196` project `:216` ‹ `:254` › | its Action (`hit.rs:181`) | the same Action again (`press_action_for` falls back to press) | the active tool's menu, unless it is the project label (`app.rs:4766`) or the Apprentice chip (`:4775`) | the pane beneath it, if any (`hit.rs:566`, QA-1685); otherwise **nothing** | no (a drag from a button is not a selection) | yes | **press** |
| `ReleaseButton(Action)` | Destructive or confirming control | 16 · ui/overlay ×4 (dialog buttons `:543`), apprentice/tier3 ×2 (`:806,:825`), cast_settings `:419`, transmuter `:266`, jobs `:1453`, scanner/form_render `:417`, cast_form, onboarding/terminal `:396`, onboarding `:469`, findings/transfer, recast, recast/group, target/render `:1925` | plain Click (nothing fires) | — | as Button | as Button | drag off cancels | yes | **release on the same target** (`hit.rs:211`) |
| `Tab(TabId)` | Classic tool tab | 1 · `ui/tab_bar.rs:243` | `SelectTab(i)` (`hit.rs:182`) | the same again | nothing (`app.rs:4785`) | the tab bar switches tool | — | yes | press |
| `TabBar` | Whole tab-bar row, under the tabs | 1 · `ui/tab_bar.rs:159` | nothing | — | nothing | `TabNext/Prev`, debounced | — | no | — |
| `Label{press,double,middle}` | Sub-tab label (Recast tabs, Ritual tabs, terminal picker) | 3 · `tools/recast/render.rs:704`, `tools/ritual/render.rs:409`, `ui/onboarding/terminal.rs:321` | `press` (select) | double → `double` (rename); triple → `press` | the tool menu (Recast tab menu `tools/recast.rs:1963`) | the pane beneath / the topmost target | — | yes | press. Middle → `middle` (close) |
| `Pane{tool,pane}` | A pane body (text, editor, card) | 39 · 22 files. e.g. `tools/mod.rs:1946` (generic), peek `:1061,:1068`, comparer ×3, oracle ×3, websockets ×3 | generic `Click(at)`: focus, then the tool acts (editor caret, etc.) | `DoubleClick`/`TripleClick` → editor token / line (`editor/handle.rs:132-133`, `render_view/select.rs:372`) | focus + `point_at` + menu | `scroll_pane` (per tool; see §3) | editor selection (`editor/handle.rs:134`) | **no** (by design) | press |
| `PaneGutter{tool,boundary}` | Split divider | `tools/mod.rs:1109` `note_gutters`, `:1122` `note_gutters_late`. 18 callers (see §3.4) | `Click` (nothing) | — | the tool menu (falls through) | — | **resize** (`app.rs:4803`, `:4882`; base snapshot, no drift; saved on DragEnd) | yes (resize cue) | drag |
| `Row{tool,pane,row}` | List/table row | 37 · 22 files. e.g. proxy/render, logger/render, lens_list, findings ×2, scanner ×2, settings ×2, ritual ×4, target ×4, target/graph ×2 | `Click`: focus + select | tool-specific: open, Enter, or nothing (§3.6) | select under the pointer + row menu | the pane | — | yes | press |
| `Point{tool,pane,index}` | Insertion point over request bytes (insertion mode only) | `tools/insertion/mod.rs:245` (per cell-run via `editor.point_cells`) | `InsertionOpenAt(i)` (`hit.rs:185`), opens the checks dropdown | same | menu (`app.rs:4795`) | the pane beneath | — | yes ("hot") | press |
| `PaletteRow(i)` | Palette result | 2 · `ui/overlay.rs:385,:1459` | Click selects | — | ignored | the palette scrolls | — | lit only, never selected (R1) | **release** → `ActivateRow` |
| `MenuRow{level,row}` | Context/quick menu row | `ui/menu.rs:500` (+ 1-cell `:531`) | highlight | — | the menu reopens at the pointer (`menu.rs` `Outcome::Reopen`, `app.rs:2614`) | `MenuPage` (`menu.rs:1105`) | — | lit **and selected** | **release** → `ActivateMenuRow`. A row unseen before the click is refused with "The menu changed · click the row again" (`menu.rs:491`) |
| `Backdrop` | Behind a modal | 8 · `ui/overlay.rs:178`, scry, jobs, cast_settings, scanner form, recast, recast/group, target | swallows; usually closes the overlay (tool-specific) | — | re-targets beneath (`hit.rs:769`) | nothing, unless `wheel_through_backdrop` (Apprentice window) | — | no | — |
| `Overlay` | A modal's body | 31 sites | swallows | — | menus: nothing | the overlay | — | no | — |

Totals: 13 variants. About 330 inline push sites.

## 2. Mouse parity

### 2a. Keyboard → mouse (from `assets/keymap.default.toml`, 51 contexts, ~600 bindings; `action.rs` ids)

Universal fallback: every bindable action is in the palette (arch rule 3). The palette opens from the pinned status hint `^P palette` (`ui/status_bar.rs:107`, a Button). Its rows scroll with the wheel and run on release. So **every action has at least a partial mouse path**, but with no typing it means wheeling through a list of hundreds of rows. Under the lens shell the `Space menu` hint and its rows are clickable too (`ui/quick_menu.rs`).

| Category / action | Mouse path | How |
|---|---|---|
| App: quit, help, palette | partial | `^Q quit` / `^P palette` status hints (press). Help has no click target except through the palette or Space ▸ App (CONV-22) |
| Project new/open/recent/save-as | yes | project label click (`tab_bar.rs:196`, `rail.rs:296`), right-click → project menu (`app.rs:4766`) |
| tab.next/prev/select.N | yes | tabs, ‹ › markers, wheel on the tab bar (classic); rail lens rows (`rail.rs:320`); lens chip → lens menu (`exchange_line.rs:117`) |
| Go/Mode/Space menus (`shell.*`, `leader.open`, `mode.*`) | yes | rail Go button (`rail.rs:425`), status mode label (`status_bar.rs:1425`), `Space menu` hint; rows are Buttons |
| focus.next/prev | yes | click a pane |
| nav.up/down/page/top/bottom | yes | wheel; click a row. Top/bottom: partial (minimap cell `lens_list.rs:860`, Oracle `new ↓` badge) |
| nav.confirm | partial | double-click a row = Enter only in some tools (§3.6) |
| nav.cancel | yes | backdrop click, dialog Cancel, help `Cancel` button (`help.rs:207`) |
| nav.context_menu | yes | right-click |
| nav.search (filter) | yes | context-line filter slot (`context_line.rs:992`) |
| layout.pane_grow/shrink, split_toggle | partial | gutter drag covers grow/shrink. **Toggle orientation has no pointer path** besides the palette |
| Recast: cast, cancel, tab new/rename/close/select/next/prev, edit target, template, history prev/next | yes | action bar (lens only, `tools/recast/bar.rs`), Label (rename = double, close = middle), `+`, attempts strip (`context_line.rs:1323`), target slot, template row |
| Recast: tab duplicate/reopen, fix CL, group cast/dialog/mode | yes | tab menu / pane menu / group chip / bench menu |
| Recast (classic shell): action bar | **partial** | the bar is lens-only. Classic needs a key or the menu |
| Ritual: tab ops, start/pause/cancel, sort, add point | partial | tabs + Show buttons + sort headers (`RitualCmd::SortBy`). Pause/cancel/add_point: palette or menu only |
| Proxy intercept: toggle, forward, drop, forward all | yes | Held/rail Proxy block (`rail.rs:506`), held menu (`tools/proxy/mod.rs:1806`), pane view chips |
| History: sort, filter chips, clear, comment, highlight, delete | yes | header click (`SortBy`), chips (`HistoryAction::Filter`, `x` clear), row menu |
| peek `v`, history.comment `c`, highlight `h/H` | **partial/no** | `v` has no click (clicking the peek keeps list focus, `proxy/mod.rs:1167`). Comment and highlight: row menu only |
| graph.pivot_open `.` | yes | right-click (pivots lead the menu) |
| Message sends (Recast/Ritual/Comparer/Transmuter), copy-as, cut/copy/paste, select all, expand selection, wrap, line numbers | yes | shared editor menu (`menu.rs` `send_entries`/`copy_as_entries`/`editor_entries`) |
| Editor caret movement, word/line select | yes | click, drag, double, triple |
| Editor undo/redo, find (F3) | **no** | not in the editor menu (only Settings has an Undo row) |
| Render: toggle/cycle/raw/image protocol | yes | border chips (`render_view/draw.rs:80,:496,:778`), `View(ViewCmd::Raw)` |
| Insertion: toggle (F9), next/prev, open, scan, mark (`m`), leave | partial | hover/click a point → dropdown → scan row. Toggle: Mode menu `i` / Space ▸ Act. **Mark: no pointer path.** menu-layout.md §8 claims "Shift+click a point" and "hold Ctrl + move". **Neither is built**: `MouseAt.mods` is read nowhere outside tests (grep: only `hit.rs:987`) |
| Scanner: open task/issue, rerun, rerun-with-changes, open in Traffic | yes | double-click row → Open (`scanner/mod.rs:1804`), row menu |
| Target: include/exclude, expand/collapse, sort, run action, scan profile, crumbs, map back | yes | tree arrows (1 cell), header sort, menu rows, crumbs (`MapCrumb`), `MapBack` |
| Graph back/forward | partial | crumbs = back to depth. **No forward click** (§8 lists `‹ ›` buttons, but only `MapBack`/`MapCrumb` exist) |
| Oracle: copy payload, newest, filters | yes | buttons (`OastCmd::CopyPayload`, `SelectNewest`) |
| Canary: form toggles, create, rename, remove | partial | form chips (`CanaryCmd::FormToggle`). New/rename/remove: menu or palette |
| Findings: status, sort column, transfer, CVSS pick | yes | header click, `TransferPick`, menus |
| Jobs: new, form, show in services, stop, browser close | yes | `JobsCmd::New/FormTool/FormField`, `BrowserCmd::Close` |
| Settings: sections, edit, key capture/chip/reset/add/remove, reveal secret | yes | rows, `SettingsCmd::Button/KeyChip/KeyReset/RevealAt`, menu |
| Extensions: enable/disable/unload/reload | partial | rows (double = go to view) + menu |
| Apprentice: toggle, start/stop/tier, approve/deny, halt, accept/discard notes | yes | status chip (left = toggle, right = menu), window buttons, `S-F9 halt` hint |
| Tutorial/tips: back/skip/OK/dismiss forever | yes (mouse-first) | `ui/tutorial.rs`, `ui/live.rs:231-533` buttons. `tip.ok`/`tip.dismiss_forever` have **no key** (`keymap.default.toml:1218-1225`) |
| Mark rows mode (`[mark_rows]`, Space marks) | **no** (direct) | entering it: Mode menu click. Marking a row: **keyboard only** (no click-to-mark) |
| Resize mode (`[resize]`, arrows) | yes | gutter drag replaces it |
| Comparer: word/byte diff, swap, items | yes | rows + double-click (`comparer/mod.rs:910`) |
| Transmuter: chain ops, smart decode | partial | `TransmuterCmd::On` (release), panel clicks. Smart decode: palette/menu |

### 2b. Mouse-only interactions → keyboard equivalent

| Mouse interaction | Keyboard | Gap? |
|---|---|---|
| Wheel scrolls an **unfocused** pane without moving focus | must focus first (Tab), then arrows | inherent, ok |
| Drag text selection / double = token / triple = line | Shift+arrows, `Alt+↑` expand, Ctrl+A | triple-line has no single-key equivalent (minor) |
| Gutter drag | Shift+F11 / Ctrl+F11, Resize mode | ok |
| Middle-click a tab to close it | `ctrl+w` (Recast) / Ritual close | ok |
| Double-click a label to rename | F2 | ok |
| Hover-selects a menu row | arrows | ok |
| Drag off a ReleaseButton to cancel | Esc / Tab to Cancel | ok |
| Header click sorts by **a given** column (`HistoryAction::SortBy`, `RitualCmd::SortBy`, `TargetCmd::SortBy/UrlsSortBy`, findings) | `s` cycles the column, `S` flips the direction | **partial**: no direct pick (CONV-22) |
| Status filter chips `2xx…5xx` (`HistoryAction::Filter`) | `history.filter.*` palette rows only, `x` clears (`keymap.default.toml:431-435`) | **gap**: no chord. The chips exist only at 80 columns (CONV-23) |
| Minimap cell jump (`lens_list.rs:860`, `target/surface_render.rs:824`) | PageUp/Down, Home/End | partial |
| Attempts-strip click on attempt N (`context_line.rs:1323`) | history prev/next, one step at a time | partial |
| Breadcrumb jump to depth (`MapCrumb`, graph crumbs) | Esc/← one level at a time | partial |
| Tree expand arrow (1 cell) | ←/→/Space | ok |
| Recast "cancel send" glyph (`tools/recast/render.rs:715`) | Esc | ok |
| Group chip `▾` mode menu | `recast.group_mode_menu` (no chord) | **gap** (palette only) |
| Render `brief/raw/hex` and image-protocol chips | `render.raw`, `render.image_protocol` = `[]` (`keymap.default.toml:217-223`) | **gap** (palette only) |
| Project label right-click menu | palette project rows | ok |
| Apprentice chip right-click menu | Apprentice keys | ok |
| Settings `RevealAt` (show a secret) | keyboard reveal | verify |
| Run chip → Tier3 approvals (`status_bar.rs:2230`) | AT keys | ok |
| Tutorial callout buttons, tip `[ OK ]` / `[ Don't show again ]` | none bound | **gap** (mouse or palette only) |
| Wheel on the tab bar switches tool | tab.next/prev | ok, but surprising (§3.3) |

## 3. Problems

### 3.1 Targets 1 cell wide or hard to hit
| Target | Site |
|---|---|
| Vertical `│` pane gutter (one cell; `trim_rule_gutters` leaves it alone, `hit.rs:385-389`) | every Cols split |
| Lens stacked gutter, trimmed to rule-fill runs only: title, meta and caveat cells do not drag (`hit.rs:391-421`) | lens shell. Short rule runs on narrow panes |
| Tree expand arrows | `tools/target/render.rs:754`, `target/surface_render.rs:426`, `target/services/render.rs:352` |
| Recast in-flight cancel glyph | `tools/recast/render.rs:715` |
| Minimap cells (one per row) | `tools/proxy/lens_list.rs:860`, `target/surface_render.rs:824` |
| Cast form `‹` / `›` steppers | `ui/cast_form.rs:203,:253` |
| Scanner form `▾` dropdown | `tools/scanner/form_render.rs:278` |
| Menu row 1-cell anchor | `ui/menu.rs:530` |
| Tab-bar `‹ ›` markers (2 cells) | `ui/tab_bar.rs:214,:252` |
| Multi-click needs the **same cell** (`max_distance: 0`, `hit.rs:663`, not configurable). On a trackpad, one cell of jitter breaks a double-click | global |

### 3.2 Hover
- Hover lights controls only. Pane, Backdrop and Overlay never light (`hit.rs:162`).
- `PaneGutter` lights as a cue but its only action is drag. A click does nothing (no keyboard focus of the split either).
- `PaletteRow` lights but never selects (R1), so the lit row ≠ what Enter runs. Deliberate, but the opposite of menus.
- Rows that appeared since the last motion are "unseen": the first click on such a row is refused with a toast (GLOBAL-07, `menu.rs:491`). With `hover=false` (no motion reports) this happens more often.
- No hover action anywhere (no tooltips). Disabled-reason text needs the keyboard or a menu.

### 3.3 Wheel
- Scroll never moves focus (`app.rs:4728`). Good, per interaction.md §7.
- Over a Button not on a pane (status bar, context line, rail rows, action bar) the wheel does **nothing**. Rail bench rows are Buttons with no Pane under them (`shell/rail.rs:385-425`), so a long bench cannot be wheeled.
- Horizontal wheel / Shift+wheel: interaction.md §6 promises horizontal scroll. `wheel_delta` returns 0 for Left/Right (`tools/mod.rs:2170`), and every overlay ignores it (`palette.rs:497`, `menu.rs:1105`, `help.rs:895`, `dialog.rs:261`). No-wrap editors cannot be scrolled sideways by mouse.
- Wheel over the classic tab bar switches **tool** (`app.rs:4709`). A scroll that overshoots a pane's top row onto the bar changes tool (debounced to 1 per 100 ms, but not blocked).
- Settings and Target say the wheel never changes a value or selection (`settings/mod.rs:3359`, `target/mod.rs:4917`). Proxy Intercept/WS forward the wheel to the editor (`proxy/mod.rs:2714-2726`). Consistent: the wheel scrolls the viewport.

### 3.4 Drag-resize coverage
| Tool | Gutter source | Resizable |
|---|---|---|
| Recast | `tools/recast/render.rs:99` (+`:270`) | yes |
| Proxy history (history/detail, req↔resp) | `tools/proxy/render.rs:314,:346` | yes, 2 boundaries |
| Logger | `tools/logger/render.rs:193,:220` | yes, 2 |
| Scanner | `tools/scanner/render.rs:88` | top vs detail only (tasks│issues static) |
| Canary | `tools/canary/render.rs:121` | top vs detail |
| Findings | `tools/findings/render.rs:54` | list vs deck (detail│viewer static) |
| Comparer | `tools/comparer/render.rs:591` | lists vs diffs (halves static) |
| Oracle | `tools/oracle/render.rs:212` | interactions view |
| Target › Services / surface | `tools/target/render.rs:225`, `target/surface_render.rs:257` | yes |
| Extensions | `tools/extensions/render.rs:41` | yes |
| Jobs, Ritual | `note_gutters_late` `tools/jobs/render.rs:72`, `tools/ritual/render.rs:281` | yes |
| Plugin tabs | `tools/plugin_tab/render.rs:773,:782` | yes |
| Generic PaneSet tools | `tools/mod.rs:1954` | yes |
| **Proxy Intercept, WebSockets** | none | **no** (static per CLAUDE.md) |
| **Transmuter** | none (`Split::Rows(&[100])` chain) | no |
| **Settings** (sections│fields) | none | **no** |
| **Apprentice lens** (`Split::Cols(50,50)`, `tools/apprentice/mod.rs:153`) | none | **no** |
| Overlays (help, palette, menus, Apprentice window 68×20) | n/a | fixed size, no drag-move or resize |
| Tab reorder by drag | not built | interaction.md §6 "Drag … reorder tabs" is **unimplemented** |

### 3.5 Text selection vs mouse capture
- Capture is always on (`terminal.rs:310-316`). The only escape is the terminal's Shift-bypass. That is documented in help (`help.rs:509`) and the dashboard (`tools/dashboard.rs:23`), but not in Settings › Mouse (GLOBAL-06, still open). No `[mouse] capture` key, no palette toggle.
- In-app selection exists only in editors and the Render view (E6). List rows, Settings, Target card, help text, toasts and status lines cannot be selected in-app, so copy goes through the menu's Copy-as rows.
- Recast **brief view** swallows clicks and drags in the request pane (`tools/recast.rs:2533-2541`): no caret, no selection there.
- Copy = `Ctrl+C` from the editor selection (byte-exact). The terminal's `Ctrl+Shift+C` never arrives (interaction.md §5).
- Shift+click extend is "best effort" (interaction.md §6). `MouseAt.mods` is carried but never read, so it is effectively not built.

### 3.6 Double-click semantics (per tool)
| Tool | Double on a row | Triple on a row |
|---|---|---|
| Proxy history, Logger (`proxy/mod.rs:1155`, `logger/mod.rs:1091`) | open exchange | open (`double = !Click`) |
| Target, Findings, Oracle (`target/mod.rs:3785`, `findings/mod.rs:2642`, `oracle/mod.rs:642`) | open/activate | same as double |
| Jobs, Comparer (`jobs/mod.rs:1309`, `comparer/mod.rs:910`) | open | = single click |
| Extensions (`extensions/mod.rs:605`) | go to view | = single |
| Plugin tab (`plugin_tab/mod.rs:1315`) | Enter | = single |
| Scanner (`scanner/mod.rs:1804`) | Open | — |
| Ritual results (`ritual/mod.rs:2026`) | read response | — |
| Settings (`settings/mod.rs:2557`) | = Enter (edit) | — |
| Apprentice lens (`tools/apprentice/mod.rs:1515`) | open handoff | — |
| **Canary** (`canary/mod.rs:1185`) | **= single (no open)** | — |
| Recast/Ritual Label | rename | = press |
| Editors | token | line |

The spec says "double = Enter" (interaction.md §6). Canary breaks it. Triple is inconsistent: open in 5 tools, single click in 4. Proxy, Logger and Comparer are the same kind of list, yet triple opens in the first two and is a single click in Comparer.

### 3.7 Right-click consistency
- On a pane or row: focus + `point_at` (caret/row moves under the pointer) + menu. Consistent (`app.rs:4751-4797`).
- On a tab or the tab bar: nothing (`app.rs:4785`). The Recast tab **Label** has a tab menu, the classic tool **Tab** has none.
- On any other Button (status hints, context-line chips, rail rows, action bar, border chips): `pane_of` is None, so it falls through to `tool.context_menu(Pointer)` (`app.rs:4790-4796`). The result is the **focused pane's** menu at the pointer, unrelated to the control. Only the project label and the Apprentice chip have their own menus.
- In the palette and dialogs right-click is ignored. In a menu it reopens at the pointer.
- Alt+M / Shift+F10 give the same menu, anchored at the selection.

### 3.8 Press vs release
- Destructive controls that fire on **press** go against interaction.md §6: Apprentice `[ Stop ]` (`apprentice/render.rs:902`), the browser `Close` (`tools/jobs/render.rs:551`), and the `S-F9 halt` status hint (`status_bar.rs:1188`, generic Button). menu-layout.md §8 says that hint "acts on release", but it does not.
- Status-bar hints are all press Buttons, whatever their action.

### 3.9 Spec drift (menu-layout.md §8)
These §8 rows are not built: Ctrl-hover reveal, Shift+click mark, Graph `‹ ›` forward/back buttons, "INSERTION mode chip" click to leave (verify), halt on release, tab drag-reorder (interaction.md §6).
