# L1 — Shell chrome and every overlay (inventory, 2026-11-27)

Lane L1 of the UI inventory. Code research only (no app run, no cargo), on
`design/ui-overhaul` @ `1140e381` (= main). Paths are relative to
`crates/hexe-tui/src/` unless they start with `assets/` (= `crates/hexe-tui/assets/`)
or `docs/`. `R:` render fn, `H:` handler, `S:` state. Line numbers are
current code. 165 commits have landed since the 2026-11-24 audit; the big
ones in this lane: **TV1–TV6** (tab registry `TabId`, per-tab descriptors,
plugin tabs `◇`), **QC1–QC4** (Quick Cast menu + Cast form overlay + Cast
handoff), **AT9** (Tier-3 run panel inside the Apprentice window), **Scry**
(comparison overlay, not an `Overlay` variant), **PL1/PL2** (layout tree,
`[layout.<tool>.<view>] tree`), **UA1/UA2** fixes (menus, pivots).

Legend for state rows: **reach** = how to get the state on screen.
PLANNED = in specs/enums, not built.

---

## 0. Nesting tree (lens shell, default)

```
Terminal frame  (ui/mod.rs:64 render)
├─ < 60×16 ─► TOO-SMALL notice (ui/mod.rs:509) replaces rows 0..h
│              └─ still drawn on top: Dialog, Projects, Walkthrough, CastForm   (ui/mod.rs:286-301)
│                 hidden (state kept): Menu, Palette, Help, Apprentice, Quick, GoToId,
│                 Tutorial card, Terminal; also Scry, tip strip, tour box, tutorial layer
└─ ≥ 60×16
   ├─ [W ≥150 & rail not hidden] RAIL col 0..16 + `│` col 17, rows 0..h-2-tip   (shell/rail.rs:270)
   │    project row · 6 lens rows · Bench label + items · Apprentice block · Proxy block
   ├─ ROW 0  (one row; tabs rect carved right of rail)
   │    ├─ lens:    CONTEXT LINE over list column (shell/context_line.rs:1623)
   │    │           │ (separator crosses row 0)
   │    │           EXCHANGE LINE over exchange column (shell/exchange_line.rs:92)
   │    │           — a tool with strip_row() draws its own row 0 (ContextLine.owned)
   │    └─ classic: TAB BAR (ui/tab_bar.rs:151) + project label right
   ├─ BODY  = active tab's ToolView::render (tool_area; strip tools get row 0 too)
   │    lens width ladder (shell/levels.rs:22-36):
   │      <100   one column: list OR opened exchange
   │      100-149 list (max(56, 48%)) │ exchange (≥36)
   │      ≥150   rail(17)│ list(62) │ exchange
   │    panes = header rule (─ / ━ focused) + content; `│` separators; layout tree (tools/layout)
   │    overlays drawn INSIDE body by ui/mod.rs:
   │      ├─ insertion legend row over host editor status row (ui/mod.rs:334)
   │      └─ mode cues: Mark rows `+`, Resize heavy gutter ┃━ (ui/mod.rs:385)
   ├─ TIP STRIP 3 rows (only while a live tip is up; panes give the rows)  (ui/live.rs:305)
   └─ STATUS LINE (ui/status_bar.rs:1966)
        forms: insertion bar | mode bar | modal-keys | normal (left · middle · right)
 Over the frame, in draw order (ui/mod.rs:271-327):
   1. SCRY overlay (AppState::scry, not an Overlay; scry/render.rs:615)
   2. APPRENTICE window "beneath" (when another overlay stacked over it; ui/overlay.rs:144)
   3. backdrop dim (all overlays except Menu / Apprentice; Quick & GoToId leave status row live)
   4. ONE Overlay (app.rs:155): Palette | Dialog | Menu | Projects | Help | Walkthrough |
      Terminal | Apprentice(window/sheet/Tier-3 panel) | Quick(Go/Mode/Space) | GoToId(prompt) |
      Tutorial(card: Map/Last/Question/Practice) | CastForm
   5. TUTORIAL layer (dim + lit anchor + callout/line/strip; ui/tutorial.rs:56)
   6. TOUR box (first-visit, no dim; ui/live.rs:425)
   7. HOVER paint (ui/mod.rs:480)
 Separate screen before the app: STARTUP prompt (ui/mod.rs:441 render_startup) + Projects overlay.
 Outside the TUI: external editor (terminal handed over), CLI errors, crash-report line.
```

Classic shell differences: row 0 = tab bar (all registry tabs incl. plugin
`◇` tabs, Extensions label carries the hooks-flag chip); framed panes (Thick
focused border); sub-tab strips inside tools; decks (tools/deck.rs) put
member titles in a slot's top border; editor status in bottom border
(tools/border.rs); no rail, no context/exchange line, no bench; Space menu
App drops `bench`/`event log`; tutorial + live tips/tours are lens-only.

Focus/keymap chain per overlay (app.rs:1690 `chain_inner`): Palette/Help/Projects
→ `[palette]`; Dialog/Walkthrough → bare `[global]`; Terminal → `[list]`;
Apprentice → `[apprentice]` (prompt: `[apprentice_prompt]>[text_input]>[apprentice]`;
Tier-3: `[apprentice_run]`, compose `[text_input]`); CastForm/GoToId → `[text_input]`;
Menu → `[menu]`; Quick → `[go_menu]`/`[mode_menu]`/`[leader]`; Tutorial card →
`[tutorial]`; Scry → `[scry_overlay]`; modes → `mode_chain`; insertion → `[insertion]`+tool
chain minus text-entry; focused rail → `[list]>[rail]`. `[tutorial]` is
prepended on Look steps, `[tip]` while a tip/tour is up (app.rs:1667).

---

## 1. Shell chrome

### 1.1 Context line (lens)

| field | value |
|---|---|
| R | `shell/context_line.rs:1623 render`; fit `:1518`; data `ToolView::context_line`; placed `ui/mod.rs:207-262` |
| Anatomy | chip (lens title; dropped when rail shown) · view switcher (or Recast tab strip, `‹ ›` window) with markers `↻ ✗ • ⏸ ?` and badges · inner group after `│` (Oracle) · crumbs · filter slot (Idle `/ filter…` / Active text / Editing field+caret) · chip label (`from`) · quick-filter chips (filter / command / lasting / sticky / held) · badges (Accent `3 new ↓`, Warn `paused`, Quiet `updating…`) · count `N flows` / `12 of 20 flows` · Recast: target slot `to https://host:port/path` + attempts strip (`‹ 4 more`, `2 400`, `A` anchor badge) or trail `3/3` |
| Open | always under lens; every element is a click target running an Action (chip → `shell.lens_menu`; collapsed switcher → `shell.view_menu`) |
| New since audit | TV5: plugin views that hint a lens are appended to its switcher as `◇ Title` (`ui/mod.rs:166-196`); a lens with one view gains a switcher `[<lens> | ◇ plugin]`. QA-2052 `held` chips (tutorial-lit) never give way. Attempt `anchor` badge (Scry A). |

| state | reach | notes |
|---|---|---|
| idle filter | any lens list, no filter | `/ filter…` with live `nav.search` key |
| filter active | type a filter, close field | text truncates to ≥10 cells (`MIN_FILTER`) before dropping |
| filter editing | `nav.search` | caret drawn only when `cx.show_focus` |
| switcher full / window / collapsed | narrow the column | collapsed → only active view; click = view menu |
| chips dropped | narrow | plain first, then lasting, then sticky/command; held never |
| crumbs | Map / Signals with constants | rightmost first |
| badges | new rows below / paused Logger | outlast chips |
| count only + chip | very narrow | chip and count are last two |
| Recast target unset | new Recast item | `unset` warning text in place of URL |
| Recast target editing | `recast.edit_target` (Ctrl+L) | field |
| Recast attempts | casts exist | older drop first, then word `attempts`, then all but shown, then `3/3` trail |
| owned row | tool draws its own row 0 (rename field) | `ContextLine.owned` |
| rail shown | ≥150 | chip suppressed (lens with rail); tool w/o lens keeps chip |
| plugin-hinted view | plugin declaring a lens hint loaded | `◇ Title` item last |
| unfocused (overlay open) | any overlay / scry / focused rail | `cx.show_focus=false`, no caret |
| **Width** | 80: full row, one column; 120: list col ≈57 cells, exchange line takes rest; 200: list 62 + exchange 119 (rail 18 eats left) | give-way order in module docs `:17-36` |

### 1.2 Exchange line (lens)

| field | value |
|---|---|
| R | `shell/exchange_line.rs:92`; data `ToolView::exchange_line(now)` |
| Anatomy | `#id` bold · `source` · `time of day` (muted, `·` in border) · comment right, muted |
| Give-way | comment cut `…`, drops <3 cells; then time; then source; `#id` never |
| States | no exchange column (<100, list showing) → not drawn; opened exchange with no rail → chip ` Traffic ` leads, click → lens menu; no selection → tool returns None (nothing drawn); comment present/absent |

### 1.3 Rail (lens, ≥150)

| field | value |
|---|---|
| R/M/H | `shell/rail.rs:270`; model `shell/app_rail.rs:141 rail_model`; H `shell/app_rail.rs:203 rail_handle` |
| Anatomy | row 0 `◆ project` (≤15 cells; click Open project…) · blank · 6 top lens rows with counts (`0`/`–` text_disabled) · 2 blank · `Bench` label · bench items (Recast tabs, Ritual attacks, Scanner tasks; group headings + indented members + `+` marked; `nothing pinned`) · fill · Apprentice block: `▸ Apprentice N` + state row `● T1 · local` / `● T2 · remote` / `○ off` / `○ halted` / **AT9:** `● run · 2 wait` / `● run · paused` / `● run · remote` · 2 blank · `Proxy` label · `● 127.0.0.1` `:8080` · `Intercept off` / `Intercept on · N` warn |
| Open | `shell.rail_focus` (palette, no chord), Tab order rail→list→exchange; `shell.rail_toggle` (palette); `shell.bench` (Space ▸ App `b`) |
| Keys | focused: `[list]>[rail]` arrows move & open; `space` → Space menu |

| state | reach |
|---|---|
| hidden | `shell.rail_toggle` → toast `Rail hidden`; **persisted** as `[layout.shell] rail_hidden = true` (app.rs:4976) — rail.rs:58 doc "per session; no [ui] key" is stale |
| not shown (<150) | toggle → `Rail shown from 150 columns`; focus → `The rail shows from 150 columns` |
| classic | focus → `The rail needs [ui] shell = "lens"` |
| focused / unfocused | Tab; `▸` accent only when focused; 16-colour/none: reverse band only when focused |
| active row | shown lens, or bench item of active Recast/Ritual/Scanner tab |
| short terminal give-way | spacers → bench to 1 + `+N more` → Apprentice state folds `● Apprentice 2` → `Proxy` label → `● Intercept off` only; lens rows never drop |
| bench scrolled | wheel over bench (RAIL_NOTE) |
| Apprentice run active | state row click → `apprentice.tier3_show`, else window toggle |

### 1.4 Tab bar (classic only)

| R | `ui/tab_bar.rs:151`; strip `:38`; titles `:122 tab_title` |
|---|---|
| Anatomy | one label per registry tab in order (16 built-ins incl. Apprentice last, then plugin tabs `◇ Title` ≤24 cells); active `active_tab()`, `tab_warn` tabs warn colour; Extensions label `+ hooks-flag chip`; `‹ ›` overflow markers (click = tab.prev/next); project label right (only when every tab fits; click → `app.project_open`, right → project menu); wheel anywhere = switch tab |
| States | fits / overflow scrolled around active / project shown or moved to status line |
| Stale doc | module header `:3` says "all 13 tools fit from 117 columns" — there are 16 built-ins plus plugin tabs |

### 1.5 Pane chrome (both shells)

| piece | source | notes |
|---|---|---|
| `pane_block` (one chrome fn) | `tools/mod.rs` (`pane_block`, `pane_block_marked`) | lens: header rule `─ Title · meta ─`, focused `━ ▸ Title`; `!` on an unfocused pane's rule = editor caveat. classic: framed, Thick when focused |
| separators / gutters | `shell/mod.rs:85-125` (`carve_cols`, `vgutter`, `hgutter_y`), `tools/layout/mod.rs` | PL1 layout tree: gutters, boundaries, persistence `[layout.<tool>.<view>] tree` (supersedes CLAUDE.md's flat `{orientation, ratio}`) |
| deck | `tools/deck.rs` | stacked pane <4 content rows → members titled in one slot's top border |
| border text | `tools/border.rs` | classic: editor status in bottom border; lens: status → status line, other text into the rule |
| glyphs | `shell/glyphs.rs` | `[ui] glyphs = auto/unicode/plain`; size bar `▏…█`/`#`, minimap `▀` (plain: none), dashed `┄`/`-`, change mark `▎`/`*`; auto = plain on `TERM=linux` / non-UTF-8 |

### 1.6 Status line

| field | value |
|---|---|
| R | `ui/status_bar.rs:1966 render`; hints `:223`; middle `:627`; layout chooser `:941`; editor segment `:1763`; lens left `:1873` |
| Anatomy (normal) | **Left**: classic `Tool › Pane`; lens `Lens › Pane` or with rail `Traffic › 11/20`; focused editor's `Ln, Col`/selection/caveat/encoding (lens); bare-name fallback. **Middle**: `│ 127.0.0.1:8080 · Intercept off/on · N pending · N logged` + TLS chip `TLS ✗ 3` / `TLS: client refused our cert · 3` (new, QA-2356) + Oracle chip `OAST ✓ 3`/`OAST …`/`OAST ✗ unreachable`/`OAST ✗ stopped` + Apprentice chip (`:1462`) + **Run chip** (AT9 `:1613`: ` Run ● 2 waiting for you `, ` Run ● starting/paused/running · remote `) + **Scry anchor chip** (`:1689`: ` A ` set · `<k> compare` · `<k> clear`) + `│ ◆ project` when tab bar/rail has no room. **Right**: newest toast, else hints from live keymap (`QUICK_CAST_HINT` "quick cast" on a request selection — new; `M-m menu`, `^Q quit`, `^P palette` pinned) |
| Clickables | hints; `N pending` → Held; Oracle chip; Apprentice chip (left toggle window, right → chip menu); run chip → run panel; anchor chip; project |

| state / form | reach | notes |
|---|---|---|
| normal | default | give-way: `› Pane` → `N logged` → listener → tool hints low-priority first; `^P palette` never; WIDE=100 hides listener below 100 cells (a stopped proxy shows at any width) |
| toast showing | any toast | left shrinks to tool; `N pending` never hidden |
| modal-keys | a Dialog with `status`, or a tool's `modal_keys` | `Tool › keys` muted, informational only (`:1048`) |
| tool modal window | tool `modal_window()` (e.g. `Rerun scan │ …`) | names itself |
| under overlay | Palette/Menu/Dialog/Help/Projects/Scry… | hints muted, not clickable; Palette drops `^P` |
| overlay-specific hints | Terminal `use / keep auto` (first start) or `use / close`; Picker `pick / close`; Help `close`; GoToId `go/cancel`; VarName `set/cancel`; Pipe `run/cancel`; Pipe busy `cancel` | `:58-99` |
| Apprentice window / Quick / GoToId open | | status stays live (hints = its keys); classic names `Mode │ …`, lens `Traffic › Mode` |
| Terminal first start | first start | `Terminal │ first start` |
| plugin tab active | plugin tab | `◇ <plugin>: <Title>` (`:1922`) |
| insertion bar | insertion mode, no overlay | `INSERTION` chip, `n/N · taxonomy`, hints `Tab next · ⏎ checks · s repeat · m mark · Esc leave` (`:1075`) |
| mode bar | Mark rows / Resize panes | ` Mark rows · N marked `; ` Resize panes · split k of n · 40/60 % · at minimum` (`:1208`) |
| tutorial | tutorial step | `Tutorial │ <label>` + step key hint + `Esc leave` (drawn by ui/tutorial.rs:426) |
| **Width** | 80: no listener, hints trimmed; 120: listener + counts; 200: everything incl. wide chip wording |

### 1.7 Toasts

| field | value |
|---|---|
| S/R | `toast.rs`; `AppState::toast` `app.rs:1793`; drawn in status right segment |
| Anatomy | level glyph (Info none, Success `✓`, Warn `!`, Error `✗`) + text, ≤44 cells (`BUDGET`) |
| States | Info/Success 4 s, Warn 6 s, Error 8 s; **background toasts** (`background_may_show` `:55`, `BACKGROUND_HOLD` 1.5 s): a job-end/import toast waits behind a weightier or recent user toast and bursts coalesce |
| History | **none** — still no toast log. Dashboard `Event log` pane is still static placeholder text (`tools/dashboard.rs:15-23`: "Welcome to hexe", CA lines). Space ▸ App `event log` opens it. PLANNED |

### 1.8 Too-small state

| R | `ui/mod.rs:509 render_too_small` |
|---|---|
| Content | `Terminal too small` (warn bold) · `W×H · hexe needs at least 60×16` · `Enlarge the window or reduce the font size.` · `<quit> quits` |
| States | plain; with Dialog/Projects/Walkthrough/CastForm still drawn over it (correction: audit said only a Dialog); dialog-in-dialog variant `Terminal too small to review this command` · `Enlarge the window to see it · Esc cancels` (`ui/overlay.rs:390`, `:487`) |
| Hidden & kept | Menu, Palette, Help, Apprentice, Quick, GoToId, Tutorial card, Terminal; Scry; tip strip; tour; tutorial layer; Apprentice placement returns None |

### 1.9 Hover

`ui/mod.rs:480 paint_hover`: restyles the topmost hoverable region under the
pointer with `theme.hovered`; disabled menu rows never light. States: none /
lit / disabled-skip.

---

## 2. Quick menus (Go / Mode / Space), prompt line

Shared: `shell/quick_menu.rs` (data, `ShellCmd`, letters `assign_keys :748`),
`shell/app_quick.rs` (rows from state, run `:675`), `ui/quick_menu.rs`
(draw). Frame `overlay_block` thick `border_focus`, bold accent title; one
underlined accent letter per row (or leading key cell); selected `▸` in
`text`; disabled rows carry a reason (activating toasts `<name> · <why>`).
`open_quick` (`:516`) refuses while Insertion/Resize mode is on:
toast `<mode> is on · <esc> leaves it first`.

### 2.1 Navigation menu ` Go to `

| field | value |
|---|---|
| R | `ui/quick_menu.rs:227 render` (layout `:164`, place `:212` centred at 42 % height); rows `shell/app_quick.rs:138 go_rows` |
| Open | `shell.go_menu` = `ctrl+g`, `ctrl+shift+g` (global, works in text entry); rail Bench label; Space ▸ App `bench` when no rail |
| Anatomy (lens) | left col heading `Lenses`: Traffic t · Held h · Map m · Findings f · Signals s · Jobs j · Apprentice a (counts as trail) · `Learn` heading: Start the tutorial k · Practice tasks b · Open example project w / Close example project y. Right col heading `Tools and pages`: Recast new item r · Ritual new item i · Transmuter u · Scry c · Settings e · Extensions x (+ hooks-flag trail) · **`Plugins` heading + up to 4 `◇ Title` rows (no letter, plugin id trail) + `+N more` → palette** (TV3/TV5) · `Bench` heading: items 1–9 with state trail, group headings disabled `a group · its items follow`, `+ ` marked; empty → note `nothing pinned` |
| Anatomy (classic) | left heading `Tabs`: tab rows from descriptors (Dashboard d, Proxy p, Target t, Scanner s, Oracle o, Canary n, Tools/jobs l, Logger g, Findings f …) with counts where they count; Learn block; right col as lens but **no Bench** |

| state | reach |
|---|---|
| counts known / uncounted | trail `N`; uncounted lens… (Go menu shows `–` via `count(None)`) |
| plugin block hidden | screen < 20 rows (`MENU_MIN_ROWS`) — heading and rows all give way |
| overflow | more lines than fit → scrolls to keep selection (offset) |
| in example project | Learn shows `Close example project` (y) |
| Width | min 40 cells, wants CUE+left(≥19)+5+right(≥24)+frame ≈ 52–60; clamped to W-4; same at 80/120/200 (centred) |

### 2.2 Mode menu ` Mode `

| R | `ui/quick_menu.rs:227`; rows `shell/app_quick.rs:262`; names `shell/quick_menu.rs:686` |
|---|---|
| Open | `shell.mode_menu` = `f8` |
| Rows | Insertion points `i` "show where a payload can go" + chord trail `F9`; Mark rows `m` "pick several, act on all"; Resize panes `r` "arrows move the split"; Intercept `t` "hold requests · now on/off" (warn when on); foot `Esc leaves any mode` |
| States | row on (mode active) / disabled: `select a request first`, `this list has no marks`, `<no_split_reason>` (`:997`); Intercept warn when on |

### 2.3 Space menu ` Space ` (`[leader]`)

| R | `ui/quick_menu.rs:519 render_space` (above status, `min(W,100)` wide, top edge `━ Space ━━`, 4 equal columns); rows `shell/app_quick.rs:309` |
|---|---|
| Open | `leader.open` = `space` in `[leader]`/`[rail]`/`[apprentice_inbox]`/list contexts with no local binding; `alt+;` global; clickable status hint |
| Go col | lenses t h m f s j a with counts (uncounted → dimmed row, no `–`); classic: tab rows |
| Act col (title `Act on #11` / `Act on <host>` / `Act on N marked` / `Act · nothing selected`) | recast r · ritual i · pick scan points… c · cast a check… z · compare with… d · transmute… x · pipe to shell… v · copy as… y · make a finding k. Map rows: include n · exclude u · run ▸ o · in Traffic w (`MAP_ACT_IDS`). In Mark rows with marks: the marked menu's own rows lead |
| Find col | filter / · search bodies ; · pivot . · go to id… g · palette p |
| App col | lens only: bench b (count) · event log l; then extensions e (flags trail) · settings , · variables… (no letter) · hooks… (no letter) · keys ? · quit q; **TV5: on a plugin tab, a `◇ <plugin>` group heading + up to 4 of the view's actions (no letters) + `+N more` → `plugin_view.actions`** |
| Disabled reasons | from the selection's context menu; `needs a request` / `not for a <kind>` / `one row at a time` / `nothing selected`; Find: `in Traffic`; pivot `nothing selected` |
| Width | 80: 20-cell columns, short names (`scan points`, `cast check`, `pipe…`, `compare…`, `make finding`, `in bodies`, `Apprent.`) below 18-cell columns (`space_short_name :637`); 120/200: 100 cells wide max, left-anchored |
| Overflow | rows that do not fit scroll with selection |

### 2.4 Prompt line (Overlay::GoToId, three kinds)

| R/S/H | `ui/quick_menu.rs:728 render_go_to_id`; `shell/quick_menu.rs:545-600`; `shell/app_quick.rs:785-886`, `verbs/app.rs:206`, `:498` |
|---|---|
| Kinds | Go to id `  # ` placeholder `request id` (`find.go_to_id`, Space ▸ Find g; outside Traffic toast `Go to id · works in Traffic`) · Pipe to shell `  $ ` `command · stdin is the selection, else the message` (`pipe.to_shell`) · Set variable `  = ` `name · the selection becomes its value` (`vars.set_from_selection`) |
| States | empty; typing; inline error (`type a request id`, `not a number`, `ids start at 1`, `no id is that large`, `works in Traffic`; `type a command`; `type a name`, `letters, digits, _ - . only`, `that name is HEXE's`); busy (pipe running: style muted, status `cancel`) |

---

## 3. Command palette

| field | value |
|---|---|
| R/S/H | `ui/overlay.rs:220 render_palette`; `palette.rs` (`entries :322`, `handle :432`) |
| Open | `app.palette` = `ctrl+shift+p`, `ctrl+p`; Space ▸ Find `p` |
| Anatomy | thick frame ` Command palette `, bottom-right literal ` Enter run · Esc close `; query `› ` + text/caret (placeholder `Type to filter actions`); rows `Category: Title` + up to 2 chords (`Ctrl+X (kitty)`), unbound-here rows dimmed `Ctrl+Space in Recast`; focus marker on selected |
| Ordering | empty query: active tool's category, Message, Navigation, other tools, Application (`Quit hexe` last), primitives; typed: fuzzy score, primitives last; runtime rows (plugin actions, pivots) via `with_runtime` |
| States | empty query; filtering; **no match → `No matching actions`** (`ui/overlay.rs:275`; audit §21 said "not located"); overflow scroll (selected kept visible); max 88 wide × 16 rows; anchored off pane borders from body row 3 (`anchored :43`) |
| Width | 80: 76 wide; 120/200: 88 |

## 4. Help overlay

| field | value |
|---|---|
| R/content/H | `ui/help.rs:178`; `help.rs:574 groups`, `:756 content`, `:841 handle` |
| Open | `app.help` = `?`, `f1`; Space ▸ App `keys ?`; `?`/`F1`/`Esc`/click outside close |
| Anatomy | frame ` Keyboard shortcuts `, bottom ` Esc close ` + scroll cue `↑ N above · ↓ N more`; query `› ` (placeholder `Type to filter keys and actions`); muted ` Project <name> · <dir>`; ` Here: <chain>`; groups: Here (chain contexts + built-ins `Editor (built-in)`, `History table (mouse)`, `Logger filter terms`, `Site map legend`), `Global · <category>`, Getting started (clickable `First-run walkthrough: …`, `Choose your terminal`), Mouse, Terminal notes (kitty state, `(kitty)`/`(tmux)` markers, macOS Option, NO_COLOR/`color = "none"`, palette pointer), divider `── Elsewhere · not active in this pane ──` |
| Rows | title + chords, `↳` lines for chords taken in this pane / typed in a text field |
| States | populated; filtering; **no match → ` No keys match "x" · Backspace edits · <palette key> searches every action`** (`ui/help.rs:310-314`; audit unsure); scrolled; classic (rail rows omitted, `help.rs:667`) |
| Width | max 100 cells; 80: full width −margin |

## 5. Context menu (generic) and app-level menus

| field | value |
|---|---|
| R/S/H | `ui/menu.rs:350`; `menu.rs` (`Menu::new :495`, `handle_at :999`); built `app.rs:3056 open_menu`, `:4116 build_menu` |
| Open | `nav.context_menu` = `shift+f10`, `menu`, `alt+m`; right click |
| Anatomy | rows (label, live chord, `✓` toggle, `danger` tag e.g. `! intrusive`, disabled reason in right column), separators, muted non-selectable `Header`s, one submenu level (`▸`), title (optional), overflow pages; max 56 wide; whole menu kept on screen (UA2) |
| States | keyboard-anchored (caret/row) vs pointer-anchored; submenu open; disabled row → reason toast, or `explains` row opens a dialog; letter jump (rows that `starts_tool` only highlight); **refresh**: rows that moved stay "unseen" 600 ms (`UNSEEN_FOR :487`) → click toast `The menu changed · click the row again`; empty (tool returns none) → not opened |

| menu | source | open | states / notes |
|---|---|---|---|
| Pivot section | `menu.rs:1293 pivot_entries_for`, `:1328`; `app.rs:4276 run_pivot`, `:4393 complete_pivot` | `graph.pivot_open` `.` in lists; Space ▸ Find `.`; first section of any context menu with a graph node | loading → one disabled row **`Pivot · loading…`** (audit: `loading…`); groups Send/Scan/Related/Evidence/Enrich/Orchestrate as muted headers + `label (N)`/`(N+)`; disabled pivots omitted; UA2: pivots duplicating the tool's own rows (and `→ … in Traffic` when the tool has Show in Traffic) dropped; Orchestrate rows `starts_tool`, intrusive tag; empty → nothing |
| Lens menu | `app.rs:3169 open_lens_menu` | click lens chip; `shell.lens_menu` | 7 lenses (shown ✓) · sep · places `Go to Recast/Ritual/Transmuter/Scry/Dashboard/Extensions/Settings` · **plugin tabs `◇ Title`** (TV3) |
| View menu | `app.rs:3243 open_view_menu` | click collapsed switcher / tab strip; `shell.view_menu` | anchored under crumb/switcher; nothing else → toast `No other views here` (`app.rs:3269`) |
| Project menu | `app.rs:~6125` | right click project label (tab bar / rail / status) | New project…, Open project…, Recent projects, Save project as… (`only a temporary project`) |
| Apprentice chip menu | `app.rs:6146` | right click status chip | Open window, Open lens, Halt (`the server is not running`) |
| Copy as | `shell/app_quick.rs:902` | `act.copy_as` (Space ▸ Act y) | title `Copy as`; Copy URL / as curl / as HTTP request; nothing → toast `Copy as · nothing to copy here` |
| Act on N marked | `shell/app_quick.rs:1096`; tool `marked_menu` | `mark.act` enter / `.` in Mark rows | none → toast `Nothing marked · <key> marks a row` |
| **Quick Cast menu (QC1/QC2, replaces old `menu-quick-cast` and `menu-insertion-checks`)** | `tools/quick_cast.rs` `menu`; `app.rs:3615 open_quick_cast`, insertion `app.rs:3468` | `scan.quick_cast` (Space ▸ Act z, editor menu, status hint `quick cast`); insertion `insertion.open` enter/space or click a point | title `Quick Cast · 3 bytes: abc → host` / `Quick Cast · inserts at the caret → host` / insertion `<taxonomy> · N checks`; `Saved Casts` header + cast rows (first = Enter default) or `No saved Casts — add TOML to <config>/casts`; `New Cast from file…`, `New Cast…`, `Ask Apprentice…` (disabled `the Apprentice is off` / no endpoint); `Checks for <ctx> · N ▸` submenu of `Quick scan for X` (or `Any check (no context match)`, `No checks match`); footer `Enter starts at once · scope checked`; ≤14 rows then scroll; toasts `Quick Cast · <why>` (no target — set one in Recast/target bar/the tab's target; `select the bytes to fuzz first`; `nothing captured — <key> opens it`) |
| Hooks menu | `hooks/app.rs:162 hooks_menu`, open `:313` | `hooks.show` (Space ▸ App hooks…, palette) | title `Hooks`; Global/Project toggle rows; broken file rows + header `then Reload hooks`; `! stopped · choose "Reload hooks" below to retry`; empty `No hooks yet. Create hooks.toml in the project …`; toast `Hook <id> is gone · Reload hooks` |
| Apprentice about menu | `apprentice/app_window.rs` (about_menu) | about-line click / `apprentice.about_menu` (palette) | Attach selection / request only / nothing |
| Plugin view actions | app.rs:3145 | `plugin_view.actions` / `[ ⋯ ]` button | anchored under the button (TV5) |

---

## 6. Modes

| mode | source | open | parts | states |
|---|---|---|---|---|
| Insertion points | view `tools/insertion/mod.rs`; legend `ui/mod.rs:334`; bar `ui/status_bar.rs:1075`; H app.rs (~3340-3500) | `insertion.toggle` `f9`/`alt+g`; Mode menu i; Space ▸ Act c; hover/click a point | candidate overlays on host editor (`OverlayKind::Candidate{hot,marked}`), `HitTarget::Point` per cell-run, legend row ` <taxonomy>  name=value   n/N  N marked (no scan-all yet)` replacing the editor status row, insertion status bar | on (toast `Insertion mode · Tab next · Enter for checks · Esc leaves`); no points (`No insertion points in this request`); wrong focus (`Insertion points apply to a request · focus one`); marked (PLANNED multi-point scan: `(no scan-all yet)` `tools/insertion/mod.rs:224`); hosts: **Recast request, Proxy history request only** (`tools/recast.rs:1604`, `tools/proxy/mod.rs:2521`); leaves on lens/view change; checks dropdown now = Quick Cast menu (§5) |
| Mark rows | `shell/app_quick.rs:953`, `:1029`; cue `ui/mod.rs:385` | `mode.mark_rows` (Mode m, no chord) | `+` bold (info) in 2nd marker cell; `[mark_rows]` space mark/a all/c clear/enter . act | supported: Traffic proxy list (`tools/proxy/mod.rs:2185`), Recast bench under lens (`tools/recast.rs:2270`); else toast `This list has no marks`; cap toast `Marked the first N rows · the cap`; marks paused state (`marks_paused :1013`); scan tasks PLANNED (spec lists them, not built) |
| Resize panes | `shell/app_quick.rs:968`, `:1130`; cue heavy gutter | `mode.resize` (Mode r); outside: `layout.pane_grow` shift+f11, `pane_shrink` ctrl+f11, `split_toggle` ctrl+shift+f11; drag a gutter | `[resize]` arrows/hjkl, shift = far, Tab next split, o turn, 0 reset | no split → toast `Resize panes · <why>`; at clamp → bar `at minimum`; saved on leave via layout writer; works on tree-backed views (PL1) |
| Intercept | Mode menu t; `proxy.intercept_toggle` ctrl+t | not a list mode; status `Intercept on`, rail `Intercept on · N` | on / off |
| Keys inside modes | `shell/app_quick.rs:716` | a mode key outside its mode → toast `That key works inside a mode · <mode> modes` | |

## 7. Dialog widget and every app-level dialog

Widget: `dialog.rs:293 Dialog`; builders `quit :405`, `destructive :458`
(arm on trigger chord `:477`), `affirm :511`, `confirm :529`; options
`with_extra` (lettered), `with_toggle`, `with_check`/`_disabled`,
`with_command` (review block), `sized_to_content` (≤100), `paragraphs`,
`grace` (input swallowed after an unrequested dialog, Esc always works),
`with_status` (keys to status line). Render `ui/overlay.rs:862
render_dialog`, buttons `:1171`, review `:555`/`:731`, too-small `:487`.
Width 58 (fit up to 100). Body: ≤4 consequences then `and N more`. Chain:
bare `[global]` (`[dialog]` keymap section exists but is empty). Answers
routed by `DialogId` (`app.rs:4673 answer_dialog`). `Purpose` enum
`dialog.rs:50`: Quit, SwitchProject, Example{tutorial}, LeaveExample,
TutorialReset, ShellDefault, ConfigBroken, Notice, Tool(ToolId),
**OverwriteCast**, **Vars**, **Pipe**, **Apprentice**.

States common to all: default button (affirm / Cancel for destructive),
armed destructive (`press again`), in grace, checkbox on/off/disabled,
command block scrolling, too small to review.

| id | title | source | reach | buttons / states |
|---|---|---|---|---|
| dlg-quit | `Quit hexe?` | `dialog.rs:405`; `app.rs:5679` | `app.quit` ctrl+q; Space ▸ App q | lists held/running (≤4 + `and N more`), idle line; keys `<quit> quits · Esc stays`; second ctrl+q / `y` confirms |
| dlg-switch-project | `Switch project?` | `app.rs:6086/6089` | picker row | affirm, or destructive when work is held |
| dlg-save-project-as | `Save project as?` | `app.rs:6116/6119` | `app.project_save_as` | as above |
| dlg-overwrite-cast **(new)** | `Overwrite the saved Cast?` | `app.rs:4056` | Cast form Save to an existing file | `<path> exists`; Cancel default; keys `Tab, Enter overwrites · Esc keeps it`; form parked and restored |
| dlg-config-broken | `Config file not loaded` | `config/app_notice.rs:126` | start with broken config (toast if another overlay up) | `[ Open Settings ]` / `[ Continue with defaults ]`; `N more files also on defaults` |
| dlg-db-damaged | `Project database was damaged` | `config/app_notice.rs:82` | project open with repaired DB | notice, `Enter or Esc closes` |
| dlg-shell-default-note | `The lens shell is now the default` | `shell/default_note.rs:96` | existing user w/o `[ui] shell`, once; never temp/example | `[ Use classic ]` / `[ Keep lens ]` (default); paragraphs |
| dlg-example-open | `Start the tutorial?` / `Open the example project?` | `tutorial/app_example.rs:183` | `example.open`, `tutorial.start` outside example | `[ Restart ]`, extra `[ Without sending ]` (w) for tutorial; toast `This is not the example project` for close outside |
| dlg-example-close | `Close the example project?` | `tutorial/app_example.rs:216` | `example.close` | |
| dlg-tutorial-reset | `Forget tutorial progress?` | `tutorial/app_tutorial.rs:1147` | `tutorial.reset`, Settings › Tutorial | |
| dlg-pipe-output | `Pipe · exit N · N ms` | `verbs/app.rs:309` | after Pipe to shell | `[ To Transmuter ]` t `[ Copy ]` c `[ Replace ]` `[ Close ]`; empty `No output · Esc closes`; toasts `Pipe did not run · <why>`, output-lost-under-other-overlay |
| dlg-variables | `Variables · <target>` | `verbs/app.rs:635` | `vars.show` | `[ Reload ]` r `[ Close ]`; `No variables yet.` + example; `! <scope> variables.toml did not load · <why>`; withheld names with reason (P0.2) |
| dlg-apprentice-remote | `Remote model endpoint` | `apprentice/app_window.rs:2000` | first use of non-loopback model | consent |
| dlg-apprentice-observe | `Observe through a remote model` | `:2096` | observe toggle with remote | `Esc keeps the observer off` |
| dlg-apprentice-request | `Request · <METHOD> <url>` | `:2432`; view `apprentice/request_view.rs` | card "Read" | read-only; `Enter or Esc closes · nothing is approved or denied` |
| dlg-apprentice-leave | `Leaving denies N pending request(s)` | `:2464` | hide/leave with pending sends | Stay default |
| dlg-apprentice-import | `Import recipe` | `:2528` | Recipe card `i` | `Enter imports · Esc cancels` |
| dlg-apprentice-clear | `Delete finished handoffs` | `:2552` | `apprentice.clear_finished` | destructive |
| dlg-apprentice-task | `Delete the task` | `:2651` | `apprentice.task_close` | destructive |
| dlg-apprentice-thread | `Start a new main thread` | `:2666` | `apprentice.new_main_thread` | destructive |
| dlg-apprentice-wipe | `Wipe Apprentice memory` | `:2682` | `apprentice.memory_wipe` | destructive |
| dlg-apprentice-lens | `Revert the memory file` / `Delete the memory file` | `tools/apprentice/mod.rs:918` | lens memory view | destructive `does it / keeps it` |
| (tool-owned) | Recast close/rename/paste/group/follow, Ritual start, Logger clear, history delete, Target scope/run/batch/nmap/creds, Findings, Jobs/browser, Oracle, Canary, Scanner rerun/cancel, Settings guard/api key/model setup | `tools/**` (count by file: target/mod 8, target/run 6, findings 4, ritual 3, …) | — other lanes |
| dlg-command-review | any dialog `with_command` | `dialog.rs:712`; `ui/overlay.rs:555-806` | Run confirms, Jobs, browser | scrollable argv block; too-small variant |

---

## 8. Project picker and startup

| surface | source | open | states |
|---|---|---|---|
| Projects overlay | S/H `project_picker.rs`; R `ui/overlay.rs:1324 render_projects` (anchored like palette, ≤88 × 16 rows) | `app.project_new/open/recent/save_as` (palette, project label, project menu); startup | modes + placeholders: New `Type a name, or a path for a folder elsewhere`; Open `Type to filter, or a path`; Recent `Type to filter`; Startup (title `hexe`) `Type to filter, a new name, or a path`; Save as. Rows: `Create project <n>` / `in <path>`, `Open <name> · exists already`, `Temporary project`, `New project`, `Save as <n>`/`Save in <path>`, `<shown> · open now`. Empty: `No other projects yet · New project… creates one`; `No matching projects · Esc, then Open project… for paths` / `· a path with / opens a folder`. Disabled: `Type a project name · letters, digits, - _ .`, `Not a valid name`, `No data directory · type a path instead`, `Not a temporary project · it is saved as it goes`, `<n> exists already · pick another name`. Checking: `Checking…` (Esc ignored). Refusals (`:185-203`, danger; Locked = warn): No project at …, is not a hexe project, belongs to another user, exists already, Cannot create … no parent folder, needs a newer hexe, is not hexe's, is open in another hexe · pid N, permission denied, see the log; same words ≤44 cells as toast when closed. Status hints `pick · close`; project hidden from status while open |
| Startup prompt | `startup.rs:135 run`; R `ui/mod.rs:441 render_startup` | `[startup] mode = "prompt"` without `--project/--temp/--example` | `hexe · HTTP EXploitation Engine` row 1, `Only test systems you own or are authorised to test` last row, picker centred; <3 rows → only picker; Esc empty / ctrl+q quits |

## 9. First run: walkthrough, "Your terminal"

| surface | source | open | anatomy / states |
|---|---|---|---|
| Walkthrough | S/H `onboarding.rs` (Step `:32`); R `ui/onboarding.rs:304` (≤84×26) | first start (not temp); `app.walkthrough` (palette, help row) | title `First-run walkthrough · k of 4`; step strip (clickable) Authorized use · Trust the CA · Proxy settings · Check; body; buttons. Footer literal per step: ` Enter I understand · Esc: ask again next start ` / ` Tab platform · c copy · Enter next · Esc close ` / ` Enter done · Esc close ` / ` Enter next · Esc close ` (hard-coded, not live keymap). Trust the CA platform tabs (Firefox, Chrome (Linux), Debian/Ubuntu, Fedora/Arch, macOS, Windows) + copy buttons; Check: live passive status lines (request seen / HTTPS seen / refused handshake). States: not acknowledged; acknowledged; closed early → `Walkthrough closed · it shows again next start`; tiny inner (<4×8) frame only; draws over too-small |
| Your terminal | S/H `onboarding/terminal.rs`, `terminal_app.rs`; R `ui/onboarding/terminal.rs:184` (≤80×22) | first start after statement; `terminal.choose` (palette, Settings › Display, help row) | list of terminals + `Also inside:` tmux/zellij/screen checkboxes, `(detected)` mark; `HEXE thinks this is X. Is that right?` / `HEXE could not tell which terminal this is.` / `Set to X (your choice).`; `This only picks which keys and pictures to show first.`; `This sets:` line; `[ Use this ] [ Skip ]`; status `Terminal │ first start`; hidden (kept) below 60×16 |

## 10. Tutorial, tips, tours, practice (lens only)

| surface | source | open | anatomy / states |
|---|---|---|---|
| First-start question | R `ui/live.rs:70 draw_card` (Question); H `tutorial/app_live.rs` (~604-730) | first start, after Your terminal, lens shell | `Welcome to HEXE`, `How much help do you want? You can change this in Settings.` → Full tutorial / Live tips only / No tutorial (`[tutorial] mode`); status `Welcome │ first start`; Esc defers |
| Tutorial map | R `ui/tutorial.rs:1140 draw_card` (Map) | `tutorial.start` (Go k, Settings › Tutorial, palette) | chapter rows `▸/✓/x name  N min`, leads `N of 3` / `No leads found yet: they are still there to find.`; Continue / Start over / Close; classic → toast `Tutorial: lens shell only · [ui] shell = "lens"` (`tutorial/app_tutorial.rs:1202`); outside example → dlg-example-open |
| Chapter step | R `ui/tutorial.rs:56` (scene `:167`, callout `:813`, line `:886`, box `:954`, strip `:1040`, status `:426`); H `tutorial/app_tutorial.rs`; data `assets/tutorial/chapters.toml` | Continue | chapters: look-around, traffic, getting-around, map, recast, insertion-points, scan, settings. Step kinds Look/Press/Do. Forms: strip (H ≤16), box ≤64 wide beside the anchor with ▼/▲ tail, one line; short words <70 cols; dim everything but anchor (16-col bold; none: `▶ ◀`). Buttons Show me / Take me back / Next / Back / Skip. `Not yet · <nudge>`. Toasts `Tutorial paused · <key> continues` (or `<go> <letter>` / `palette: Start the tutorial`), `<title> needs the example project · skipped` |
| Last card | R `ui/tutorial.rs:1296` | finish | `Tutorial complete`, leads line, keys; Keep exploring / Set up my browser / Open a project |
| Practice list | R `ui/live.rs:124-193` | `tutorial.practice` (Go b) | tasks redirect, account, group, recipe, decode, unseen, **variable** (new, P0.2) with `[x]` and `Hint: …`; outside example: `Practice runs in the example project…` + `[Open example project] [Close]`; status `Practice │ example project` |
| Tip strip | R `ui/live.rs:305 draw_tip`; data `assets/tutorial/tips.toml` | triggered moments | 3 rows above status, `[ OK ] [ Don't show again ]` (`tip.ok`/`tip.dismiss_forever` unbound); short line <70 cols; tips: selection, scan-done, out-of-scope, rail-hidden, wrap, held, curl, dead-keys, apprentice-threads-memory, intrusive, **hook-flag, vars-withheld, plugin-error, plugin-key-lost** (4 new); `Tip hidden · Settings › Tutorial brings it back`; never during tutorial / over a dialog; ≤3 showings |
| Tour box | R `ui/live.rs:425 draw_tour`; data `assets/tutorial/tours.toml` | first visit | ≤64 wide, ≤3 lines, no dim, never modal; tours held, map, findings, signals, jobs, bench, ritual, recast, transmuter, apprentice, **recast-withheld, plugin-tab** (2 new) |

## 11. Apprentice window and lens

### 11.1 Window / sheet (Overlay::Apprentice)

| field | value |
|---|---|
| R/H | `apprentice/render.rs:152` (placement `:65`, edge `:374`, about `:454`, prompt `:630`/`:755`, cards `:2063`, states `:1650-1900`); H `apprentice/app_window.rs` (open `:1225`, hide `:1291`); cards `apprentice/cards.rs` |
| Open | `apprentice.toggle` ctrl+shift+a / alt+shift+a; status chip; rail block; `apprentice.start`/`start_tier2` (palette) open it; `apprentice.halt` shift+f9 / f21 |
| Placement | ≥100 cols and ≥10 rows tall: window 68 × ≤20 bottom-right, 1-cell right gutter, panes not dimmed; else sheet above status (≥6 rows, up to half); None below 60×16. Stacks under Quick/menus (`beneath`) |
| Anatomy | top edge (chip, place/remote label, thread), about line (attach state; click → about menu), thread strip, tool lines (3), exchange (MCP or driver) + handoff cards (Recipe, **Cast** (new, QC4), Note, Send, Check, Refusal, Task, Memory) with buttons, spinner row, prompt line |
| Keys | `[apprentice]` a/d/x note, y/n send, i/c/o recipe, ←/→ buttons, z zoom → lens; prompt `[apprentice_prompt]` enter send, shift/alt+enter newline, up/down history |

| state | text / reach |
|---|---|
| unavailable | `Apprentice unavailable.` (no project) + Retry |
| off | `Apprentice is off.` + `It lets an MCP client, or a local model, read this project…`, `Read-only and local by default…`, `Tier 2 (scope-caged send) is started from the palette only.`, **`Tier 3 (autonomous run): palette › Tier 3 run panel.`** (new) ; prompt `Apprentice is off · <start route>` |
| halted | `Halted at <t> · N pending sends denied.` |
| listening | `Listening on <addr> · <tier>` + MCP hint; Tier 1 / Tier 2 sentence |
| driver intro | local model: what goes where (`Your questions and what it reads go to that server.`, memory sentences) / `Not ready` |
| remote endpoint | `Prompts and tool results go to <ep>… (allowed by config).` warn |
| prompt | placeholder `ask the Apprentice…`; disabled reasons; answering `answering… · <key> stops` |
| card focus moved | first key only says so (QA-1823) |
| scrolled / held | above cue for tall cards (UA1), `held` stops following |
| pending sends | Send cards with Approve/Deny; hide → dlg-apprentice-leave |
| Tier 2 palette start | still no confirm (`app_window.rs:373`); copy says palette only (Settings also has a button) |

### 11.2 Tier-3 run panel (AT9, new since audit)

| field | value |
|---|---|
| R/S | `apprentice/tier3.rs:540 render`, `:559 render_panel`, placement `:932`; `Window.tier3: Option<Tier3Panel>` (`apprentice/mod.rs:117`) |
| Open | `apprentice.tier3_show` (palette only, unbound); rail state row while a run is active; status Run chip |
| Placement | window grows: width W/2 clamped 68..110, height 2/3 H clamped ..32; sheet <100 cols |
| Anatomy | title with plain posture label (`Safe requests go out without asking; every state-changing request, check and tool run waits for you` / `Every request waits for you` / `Allow always is ON (…)`), upload-disclosure banner (remote = leaves the box), sub-view switcher Run · Plan · Activity · Findings · Coverage · Approvals, body, button bar (Approve / Deny / Deny all / Read all / Clear goals / Cancel item), separated `Allow always` line + fail-closed note, compose line (message / inject goal) |
| Keys | `[apprentice_run]`: ←/→ tab, ↑/↓ select, y approve, n deny, N deny all, A allow always, s start, p pause, r resume, S stop, m message, g inject goal, G clear goals, x cancel item, z zoom |
| States | not started (Start offer + planned disclosure); starting; running; paused; waiting N (`Request k of N · …`); detail open/scrolled; compose open (`[text_input]`); stopped/ended (`Last run` / `Next run`); remote vs local; approvals settle-time (an approve only applies to a request on screen ≥ settle time, AT9 fixes); hide/halt/quit = deny |

### 11.3 Apprentice lens (ToolId::Apprentice)

| field | value |
|---|---|
| R/H | `tools/apprentice/render.rs:284` (layout `:73`, context line `:119`, memory `:536`, inbox ~`:975`, thread `:1147`, activity `:1395`, cage `:1555`, detail ~`:1897`); `tools/apprentice/mod.rs` |
| Open | `apprentice.show` (Go a, Space ▸ Go a, rail row, chip menu `Open lens`); `apprentice.zoom` z/alt+z from window; `apprentice.view.*`; view next/prev ctrl+shift+. / , (alt+→/←) |
| Views | inbox · thread · activity · cage · memory |
| Empty states | `No handoffs yet` (+ `<key> opens the window`); `No conversation yet`; `No tool calls yet` / `No tool call matches the filter`; `Nothing dropped yet. The cage drops any request outside your scope…`; cage off `Nothing reads this project and nothing is sent while it is off.`; memory: `No project is open`, `Memory is off` (`Nothing under apprentice/memory/ is read or written. Turn it on in Settings › Apprentice.`), `No memory yet`, `Cannot read it · <e>`; detail `Nothing selected` |
| Classic | **reachable**: ToolId::Apprentice is the 16th tab in the classic tab bar and `apprentice.show` in the palette; it has no classic Go-menu row (descriptor `palette: []`) — audit said "unknown" |
| Width | <100 one column (inbox list or detail), ≥100 list │ detail/peek, ≥150 + rail |

## 12. Scry overlay (new since audit)

| field | value |
|---|---|
| R/S | `scry/render.rs:615 render`; `AppState::scry` (app field, not Overlay); `scry/view.rs` DiffView |
| Open | `scry.anchor` shift+f12 (mark A), `scry.compare` ctrl+f12 (open A vs current), other tools via `AppRequest::OpenScry`; `scry.clear_anchor` |
| Anatomy | title `Scry · A: …  ↔  B: …`; part switch Request│Response (`mouse.scry_part`); summary (`A <n> · B <n> · …`, `decoded body`/`raw body — why`, `binary — showing byte diff`); side-by-side editors or `Unified · <part> · - A  + B`; hints req/resp · layout · words/bytes · decoded/raw · to Scry |
| Keys | `[scry_overlay]`: n/]/ctrl+shift+./alt+→ next diff; N/[/… prev; u layout; b mode; d decoded |
| States | loading `Loading from history…`; comparing `Comparing…`; identical `Identical <part>s` / `Identical · the same bytes on both sides`; missing `No <part> on either side / side A / side B` + `The switch above shows the <other>`; too large `Too large to compare (N MiB)`; failed `Not compared` + reason; load error `Could not load A or B / A / B`; `No lines to show`; binary; decoded vs raw fallback |
| Chrome tie-ins | status anchor chip ` A ` set; Recast attempts strip `A` badge |

## 13. Quick Cast form (Overlay::CastForm, new since audit)

| field | value |
|---|---|
| R/S | `ui/cast_form.rs` render (centred, ≤76 wide, label col 12); `tools/quick_cast_form.rs` |
| Open | Quick Cast menu `New Cast from file…` (`cast.from_file`) / `New Cast…` (`cast.new`); a Cast handoff card (`Proposed Cast → host`) |
| Anatomy | title `Quick Cast from file → host` / `New Cast → host` / `Proposed Cast → host`; one row per field (Name, Save as, Payloads kind, From/To, Min digits, Characters, Items, File, Insert, Encoding, Encode chain `‹ + candidate ›` `[−]`, Save); live preview line; help (or error) line; keys line; `[ Run ] [ Cancel ]` |
| Keys | `[text_input]`; footer per field: `Enter runs · Tab next field · Esc cancels`, `Space adds · Backspace removes · Enter next · Esc cancels`, `Enter next field · Shift+Tab back · Esc cancels` (literal strings) |
| States | empty default (`New Cast` selected); field error; waiting `Working…`; save exists → dlg-overwrite-cast; saved toast `Saved Cast <n> · <path> · shadows the built-in`; draws over too-small |

## 14. External editor handoff

| field | value |
|---|---|
| Source | `external_editor.rs` (plan/temp/run/outcome); app hooks `app.rs:~5513`, `:7161` |
| Open | `editor.external` ctrl+e in a focused editable message editor |
| Flow | terminal suspended (alt screen/raw off), `<stem>.http` in 0700 dir, editor argv (no shell), resume |
| States / toasts | built-in configured → `No external editor configured · see CONFIG.md`; read-only editor refuses; success `Applied edit from <editor>` (+ `· final newline dropped`, LF-head warn); `No changes`; fallbacks `nvim: not found · … kept the built-in editor`; errors `Cannot write the temp file`, `Cannot hand over the terminal`, `Lost track of <editor>`, `Edited file over N MiB · discarded`, `Cannot read the edited file`; non-zero exit discards |

## 15. Plugin-tab chrome (TV3–TV6, shell side only)

| piece | where | notes |
|---|---|---|
| marker `◇` | `tools/plugin_tab::marker` | hexe-drawn; titles clamped 24 cells, plugin id 16 |
| tab bar label | `ui/tab_bar.rs:122` | classic |
| Go menu `Plugins` block | `shell/app_quick.rs:174-225` | ≤4 rows, `+N more`, hidden <20 rows |
| lens menu places | `app.rs:3191` | |
| lens switcher hint | `ui/mod.rs:166` | `◇ Title` last |
| Space ▸ App plugin actions | `shell/app_quick.rs:432` | ≤4, no letters |
| status left | `ui/status_bar.rs:1922` | `◇ <plugin>: <Title>` |
| actions menu `[ ⋯ ]` | `app.rs:3145` | |
| tips/tours | plugin-error, plugin-key-lost, tour plugin-tab | |
(Plugin tab body = Extensions lane.)

## 16. CLI and crash (outside TUI)

`cli.rs`, `main.rs`, `terminal.rs`: usage errors (exit 2), `needs an
interactive terminal (stdin and stdout must be a TTY)`, config errors,
crash `hexe: crash report written to <path>` after restore. No in-app crash
screen (unchanged).

---

## 17. Width behaviour summary (80 / 120 / 200)

| surface | 80×24 | 120×40 | 200×50 |
|---|---|---|---|
| shell | one column; row 0 = context line; opened exchange replaces list (exchange line + chip) | list ≈57 │ exchange ≈62; two row-0 lines | rail 17│ list 62 │ exchange 119 |
| status line | no listener; hints trimmed; editor segment short | listener + counts | wide chip wording |
| Go menu | ≈56 wide centred (plugins hidden if H<20) | same | same |
| Space menu | 80 wide, 4×20 cols, short names | 100 wide, left | 100 wide, left |
| palette / projects | 76 wide | 88 | 88 |
| help | 76–78 | 100 | 100 |
| dialog | 58 (fit ≤78) | 58 / ≤100 | 58 / ≤100 |
| context menu | ≤56 at pointer/caret | same | same |
| Apprentice | sheet above status | window 68×20 | window 68×20; Tier-3 panel 100×32 at 200 |
| tutorial callout | box ≤64, short words <70 cols; strip when H ≤16 | box 64 | box 64 |
| tip strip | short line (<70) | full | full |
| Cast form | 76 (W-2=78) | 76 | 76 |
| walkthrough / terminal | ≤78 / ≤78 | 84×26 / 80×22 | same |

## 18. Corrections to the 2026-11-24 audit (inventory.md)

| # | old claim | now | cite |
|---|---|---|---|
| 1 | §0: overlay list Palette…Tutorial (11) | 12 variants: **CastForm** added; **Scry** is a separate app-level overlay drawn before `Overlay`; Apprentice can sit "beneath" another overlay | `app.rs:155-184`; `ui/mod.rs:281`; `ui/overlay.rs:144` |
| 2 | §0 too-small: "a Dialog still shows" | Dialog, **Projects, Walkthrough, CastForm** all still draw; Scry/tip/tour/tutorial hidden | `ui/mod.rs:286-301` |
| 3 | §0 lens table in `shell/lens.rs:67-151` naming tools | tables now derived at compile time from per-tab descriptors (`tools/descriptor.rs`); `LensDef.tool` is the descriptor's home tab | `shell/lens.rs:1-15`, `:174` |
| 4 | §2 `ovl-palette` no-match "not located" | `No matching actions` | `ui/overlay.rs:275` |
| 5 | §21.3 help no-match unknown | ` No keys match "x" · Backspace edits · <k> searches every action` | `ui/help.rs:310-314` |
| 6 | §2 `menu-quick-cast` "one row per check… Empty: No checks loaded" and §3 `menu-insertion-checks` "Quick scan for X rows" | one unified Quick Cast menu (QC2): Saved Casts, New Cast from file…, New Cast…, Ask Apprentice…, then `Checks for <ctx> · N ▸` submenu; footer `Enter starts at once · scope checked`; also the insertion dropdown | `tools/quick_cast.rs:1-47`; `app.rs:3468`, `:3615` |
| 7 | §2 `menu-pivot` muted `loading…` | `Pivot · loading…`; UA2 dedupes pivots against the tool's own rows | `menu.rs:1293-1335` |
| 8 | §1 status bar listed listener/intercept/Oracle/TLS/Apprentice chips | + **Run chip** (Tier 3), **Scry anchor chip**, `quick cast` hint, plugin tab name | `ui/status_bar.rs:1613`, `:1689`, `:111`, `:1922` |
| 9 | §14 Apprentice: no Tier 3 | Tier-3 run panel inside the window (6 sub-views, `[apprentice_run]`), rail `● run · N wait`, off-state copy names it; Cast handoff card | `apprentice/tier3.rs`; `shell/rail.rs:590-640`; `apprentice/render.rs:1721` |
| 10 | §14 "Reachability under the classic shell is unknown" | Apprentice is the 16th classic tab; palette `apprentice.show`; no classic Go row | `tools/mod.rs:175-177`; `tools/apprentice/mod.rs:1062-1070` |
| 11 | §1 rail "session" hidden | rail_hidden persisted to `[layout.shell]` (rail.rs:58 doc stale) | `app.rs:4976-4990` |
| 12 | §18 tips list (10), tours (10), practice (6) | tips 14 (+hook-flag, vars-withheld, plugin-error, plugin-key-lost), tours 12 (+recast-withheld, plugin-tab), practice 7 (+variable) | `assets/tutorial/*.toml` |
| 13 | §4 Purpose/app dialogs | + `Overwrite the saved Cast?` (OverwriteCast), Purpose gains Vars/Pipe/Apprentice | `app.rs:4056`; `dialog.rs:50-92` |
| 14 | §2 Go menu right column | + `Plugins` heading with ≤4 plugin tabs and `+N more`; lens menu + Space ▸ App list plugin tabs/actions | `shell/app_quick.rs:170-225`, `:432` |
| 15 | §3 `mode-insertion` handler `app.rs:2546-2780`; line refs throughout (`status_bar.rs:1018/1144/1384`, `app.rs:2359/2825/2453/2506/4712/4733/4264`) | drifted: insertion ~`app.rs:3340-3500`; `status_bar.rs:1075/1208/1462`; `app.rs:3056/4116/3169/3243/~6125/6146/5679` | — |
| 16 | U7 plan: go-to chords (`ctrl+shift+r i h w o m s j`) unbound | still bound in `[global]`; only `findings.show` lost ctrl+shift+g (now `alt+shift+f` only) | `assets/keymap.default.toml:62-260` |
| 17 | CLAUDE.md `[layout.<tool_id>] {orientation, ratio}` | layout tree PL1: `[layout.<tool>.<view>] tree` (plugin tabs `…main`/`…stacked`) | `tools/layout/mod.rs:1-30`; `tools/plugin_tab/mod.rs:28-33` |
| 18 | tab bar | stale doc "13 tools fit from 117 columns"; now 16 built-ins + plugin tabs, TabId slots | `ui/tab_bar.rs:3`; `tools/tab.rs` |

## 19. PLANNED / not built (lane scope)

1. Toast history / event log (Dashboard pane is placeholder).
2. Insertion multi-point scan (`no scan-all yet`); insertion on the Intercept editor.
3. Mark rows over scan tasks (spec lists Traffic, Recast bench, scan tasks; only first two).
4. In-app crash/error screen.
5. Map lens tree+card beyond U8/U9 (other lane).
6. Live tip keys (`tip.ok`, `tip.dismiss_forever`) have no default chord (user's keymap pass).
7. Tier 2 start from palette without confirm (copy/behaviour mismatch with Settings button).
8. `Ask Apprentice…` Cast proposal requires the built-in driver (AP6/AT); off → disabled.

## 20. Counts

Surfaces inventoried: 62 (chrome 11: context line, exchange line, rail,
tab bar, pane chrome, glyphs, status line, toasts, too-small, hover,
startup; quick/prompt 4; palette 1; help 1; context menu + 12 app menus =
13; modes 4; dialog widget + 21 app-level dialogs = 22 (tool-owned
excluded); picker 1; walkthrough + terminal 2; tutorial/tips/tours 7;
Apprentice window, Tier-3 panel, lens 3; Scry 1; Cast form 1; external
editor 1; plugin chrome 1 — some overlap counted once).
States enumerated: ≈ 210 rows/bullets across the tables.
