# Group 1: Shell chrome (`g01-shell`)

Screens: `shell-context-line`, `shell-exchange-line`, `shell-rail`, `shell-tab-bar` (classic, one look), `shell-status-bar`, `shell-mode-bar`, `shell-toast`, `shell-too-small`, `shell-hover`, capture set `shell-main`.
Paths are relative to `crates/hexe-tui/src/`; captures to `captures/before/`. Live checks ran in my own instances `a01-main` (example, truecolor) and `a01-nc` (`NO_COLOR=1`), both stopped.

## Summary

1. The frame is sound: one context row, one status row, a stated give-way order, hints from the live keymap, focus that survives NO_COLOR, a too-small notice that keeps `Ctrl+Q`. Nothing is broken at 80x24, 120x40 or 200x60.
2. The one thing that misleads: row 0 of Traffic reads `proxy · 127.0.0.1:9006` and the project chip `◆ example :9006`. Both are the **target's** address, not the proxy listener. The capture agent and `conventions.md` both read it as the listener (SHELL-01).
3. The status row answers "where am I" only together with the lens chip. Below 150 columns it starts with a bare `2/20`, the project name is not on screen in Traffic and Map, and `. pivot` and `/ filter` never appear in the hints (SHELL-08, SHELL-09).
4. A toast takes the whole hint segment at every width, also under an open quick menu, where it hides `letter run · Esc close` (SHELL-05, SHELL-06). Toast cutting itself is fine (ends in `…`).
5. The rail works by mouse and keys, but focusing it changes nothing in the status row and leaves `Enter open` there, which is false while it has focus (SHELL-02).

Counts: 15 findings. Major 1, minor 10, polish 4. Fix now 10, needs owner decision 5.

## Works well, leave alone

- Give-way of the status row at 80 columns keeps the pane's first action, the way out and `^P palette · Space menu` in every lens (`shell-context-line/80x24__lens-*.txt`).
- `Space menu` against `M-; menu` is chosen by what Space does in the focused pane (Held, Signals, Mark rows show `M-; menu`).
- The opened exchange at 80 columns: `Traffic  #1 · proxy · 01:05:55 UTC` on row 0 and `^R recast · Esc back · ^P palette · M-; menu` below (`traffic-exchange/80x24__data.txt`). Two keys to a ready request, no copy-paste.
- Rail focus without colour: reverse video moves from the list row to the rail row (`shell-rail/200x60__nocolor-focus-rail.ansi`, new). In colour the `▸` turns from muted to accent.
- Rail at the 150-column boundary: present at 150, gone at 149, the list and exchange keep their selection (live).
- The Held line and the rail's Proxy block show the live listener (`proxy 127.0.0.1:45541`, `● 127.0.0.1 :45541`, equal to `hx.sh ports`). See "Contradicts conventions.md".
- Toasts: level glyph before the text, a long one is cut with `…` (60 columns: `External tools are unavailable in the…`), newlines flattened (`toast.rs:157-163`, `ui/status_bar.rs:2019`).
- Too small: centred notice with the live size, the minimum and `Ctrl+Q quits`; wraps cleanly at 40x10 and 30x10; the screen comes back (`shell-too-small/*`).
- Mode bars: `INSERTION 1/5 path.segment`, `Mark rows · 2 marked`, `Resize panes · 47/53 %`, each with its keys and `Esc leave`/`done`. At 80 columns Resize panes says why it cannot act (`one pane here · open the exchange`) in the Mode menu row and in the status row.
- Hover on list rows and on status-row hints (`shell-hover/120x40__row.ansi`, `…__status-hint.ansi`: background `#2a2e37`).
- `shell-main` colour sets: 256 uses only `38;5;n`, 16 only `3x/9x`, NO_COLOR only bold/underline/reverse; layout identical in all three at all three sizes.

## Findings

### SHELL-01  Row 0 shows the target's address where a reader expects the proxy listener
- Severity: major
- Screen: shell-context-line, shell-rail   Sizes: all
- Evidence: `shell-context-line/80x24__data.txt` row 0 ` Traffic  proxy · 127.0.0.1:9001  / filter…   2xx 3xx 4xx 5xx  static scope  20`; `shell-context-line/200x60__data.txt` row 0 ` ◆ example :9001 │ proxy · 127.0.0.1:9001   / filter…`, while the rail of the same capture says `Proxy / ● 127.0.0.1 / :8080`. Live (`a01-main`): `hx.sh ports` gave proxy `127.0.0.1:45541`, shop `127.0.0.1:9006`; row 0 read `◆ example :9006 │ proxy · 127.0.0.1:9006`, Held read `proxy 127.0.0.1:45541`. `proxy` is the active view and `127.0.0.1:9006` is the folded Host column (`tools/proxy/render.rs:116-119`), joined by `· ` (`shell/context_line.rs:1122-1131`); the project chip carries the shop's port (`shell/app_rail.rs:104`). `capA-index.md` ("Traffic shows the real listener (e.g. 9001)") and `conventions.md` §7 both took it for the listener.
- Skill: Visual Hierarchy and Accessibility (meaningful labels); Choose the Layout from the Work › "Labels, units, freshness".
- Change: the folded column says what it is (a `host` label before the address), and the example project's chip does not show a bare second port next to the listener's. A user who sets up a browser reads the listener from one place only.
- Acceptance: `--example`, Traffic at 80x24 and 200x60: no cell of row 0 shows `proxy` directly followed by an address that differs from `hx.sh ports` line 1; the folded host is labelled.
- Bucket: fix now
- Files: `tools/proxy/lens_list.rs` (crumb text, group 4), `shell/context_line.rs`, `shell/app_rail.rs`
- Verified by: live run

### SHELL-02  A focused rail leaves the list's hints in the status row, and `Enter open` is false
- Severity: minor
- Screen: shell-rail, shell-status-bar   Sizes: 200x60 (any width from 150)
- Evidence: `shell-rail/200x60__focus-rail.txt` last row ` Traffic › 2/20 │ Intercept off   Enter open · ^G go to · F8 mode · ^R recast · M-I ritual · F9 points · . pivot · / filter · ^Q quit · ^P palette · Space menu`, identical to `shell-rail/200x60__data.txt`. Live: `Shift+Tab` (rail focused), `Enter` → nothing opens, focus returns to the list (`shell/app_rail.rs:217-220`); `Up`/`Down` switch lens at once (`:196-204`). The status row has no rail case (`ui/status_bar.rs:1661-1700`).
- Skill: Input, Focus, and Editing › "Show a short footer for currently available actions".
- Change: with the rail focused the left segment says so and the hints are the rail's: move, enter the lens, `Space menu`, `Esc back`.
- Acceptance: 200x60, `Shift+Tab` from the Traffic list: the last row no longer contains `Enter open`; it names the rail and shows hints for `↑↓` and `Enter`.
- Bucket: fix now
- Files: `ui/status_bar.rs`, `shell/app_rail.rs`
- Verified by: live run

### SHELL-03  At 120 columns the Traffic line shows fewer chips and a barer count than at 80
- Severity: minor
- Screen: shell-context-line, shell-exchange-line   Sizes: 120x40 (and 100–149)
- Evidence: 80: `… / filter…   2xx 3xx 4xx 5xx  static scope  20`; 120: ` Traffic  proxy · 127.0.0.1:9001  / filter…   static  20 │ #2 · proxy · 00:49:05 UTC` followed by about 35 blank cells; 200: `static scope   20 flows`. The line is fitted into the list column only (57 cells at 120), `shell/context_line.rs:1504-1560`, steps `:1425-1440`.
- Skill: Responsive Behavior ("Use constraints and content priorities"); CONV-23, CONV-12 (both local fix).
- Change: a wider terminal never shows fewer filter chips than 80 columns does; the count keeps its noun when the exchange side of row 0 has free cells.
- Acceptance: Traffic with 20 flows at 120x40: row 0 contains `2xx 3xx 4xx 5xx`, `static`, `scope` and `20 flows` (or the hidden chips are one click away behind a visible marker).
- Bucket: fix now
- Files: `shell/context_line.rs`, `shell/exchange_line.rs`
- Verified by: capture

### SHELL-04  A collapsed view switcher does not look like a switcher
- Severity: minor
- Screen: shell-context-line   Sizes: 80x24, 120x40, 200x60 (Traffic with data)
- Evidence: `shell-context-line/120x40__data.txt` ` Traffic  proxy · 127.0.0.1:9001 …` against `80x24__empty.txt` ` Traffic  all  proxy  sockets   / filter…`. In the `.ansi` the lone `proxy` is drawn as the active chip (`48;2;51;65;90`, bold) with no mark that `all` and `sockets` exist. The switcher collapses before any chip goes (`shell/context_line.rs:1430-1436`). No hint names the view keys in Traffic at any size.
- Skill: Input, Focus, and Editing › Basic navigation ("discoverable focus movement"); CONV-16 (chips with `▾`).
- Change: a collapsed switcher carries the same `▾` other menu chips use, so the reader sees there are more views and that it opens a menu.
- Acceptance: Traffic at 80x24 with data: row 0 shows `proxy ▾`; a click on it opens `all / ✓ proxy / sockets`.
- Bucket: fix now
- Files: `shell/context_line.rs` (`switcher_parts`, `:861`)
- Verified by: capture

### SHELL-05  A toast under an open quick menu hides the menu's key line
- Severity: minor
- Screen: shell-toast, shell-status-bar   Sizes: all
- Evidence: `shell-toast/120x40__toast-under-space-menu.txt` last row ` Space │ Intercept off      Nothing marked · Space marks a row` (the Space menu is open; its `letter run · Esc close` is gone for the toast's 4 s). `ui/status_bar.rs:1880` builds no hints while a toast exists.
- Skill: Input, Focus, and Editing › "Keep essential instructions visible".
- Change: while a quick menu, palette, help or context menu is open, its key line stays; an older toast is dropped or waits.
- Acceptance: `F8 m Enter Esc Space` within 2 s: the last row shows `letter run · Esc close`.
- Bucket: fix now
- Files: `ui/status_bar.rs`
- Verified by: capture

### SHELL-06  Mark rows at 80 columns drops `Enter act` and keeps `│ Intercept off`
- Severity: minor
- Screen: shell-mode-bar   Sizes: 80x24
- Evidence: `shell-mode-bar/80x24__mark-rows-2.txt` ` Mark rows · 2 marked │ Intercept off         Space mark · M-; menu · Esc leave`; at 120: `Space mark · Enter act · a all · c clear · M-; menu · Esc leave`. The fit test counts the middle segment before the hints (`ui/status_bar.rs:1291-1296`) and `act` is not in the kept set (`:1301-1304`).
- Skill: Input, Focus, and Editing › footer for currently available actions; Responsive Behavior (content priorities).
- Change: in a mode the middle segment gives way before the mode's own keys; with rows marked, `Enter act` is on screen at 80 columns.
- Acceptance: 80x24, `F8 m Space Space`: the last row contains `Enter act`.
- Bucket: fix now
- Files: `ui/status_bar.rs`
- Verified by: capture

### SHELL-07  A toast replaces every hint even when 100 cells are free
- Severity: minor
- Screen: shell-toast   Sizes: 120x40, 200x60
- Evidence: `shell-toast/200x60__info-nothing-marked.txt` last row: ` Traffic › 2/20 │ Intercept off` + about 130 blanks + `Nothing marked · Space marks a row`. Live at 200: `✓ Sent to Recast #4 · Alt+Shift+R shows it` alone on the row for 4 s; errors stay 8 s (`toast.rs:27-31`).
- Skill: Input, Focus, and Editing › "Keep essential instructions visible while a task is running".
- Change / options: (a) from 120 columns the toast sits left of the hints, which give way by their normal rank; (b) the toast keeps the row but the pinned tail `^P palette · Space menu` stays; (c) leave. Recommend (a).
- Acceptance (a): 200x60, `Ctrl+R` on a Traffic row: the last row shows both `✓ Sent to Recast` and `Enter open`.
- Bucket: needs owner decision (status-row composition, `docs/ux/shell.md` §5)
- Files: `ui/status_bar.rs`
- Verified by: live run

### SHELL-08  The two global menus outrank the pane's own keys; `. pivot` and `/ filter` show only from about 150 columns
- Severity: minor
- Screen: shell-status-bar   Sizes: 80x24, 120x40
- Evidence: `shell-context-line/120x40__data.txt` `Enter open · ^G go to · F8 mode · ^R recast · M-I ritual · F9 points · ^P palette · Space menu` (no pivot, no filter); `80x24__lens-signals.txt` ` Signals │ Intercept off   ^G go to · F8 mode · ^Q quit · ^P palette · M-; menu` (no key of the screen at all); `80x24__lens-findings.txt` `n new · ^G go to · F8 mode · …`. Rank in `ui/status_bar.rs:379-392` (`go to`, `mode` rank 1, the pane's third hint onward rank 2).
- Skill: Input, Focus, and Editing › footer; owner's rule that the pivot path matters most.
- Options: (a) pane hints before `F8 mode`, and `. pivot` ranked with the first two on list panes; (b) keep the order, drop `F8 mode` below 120 since `Space menu` reaches modes; (c) leave. Recommend (a).
- Acceptance (a): Traffic list at 120x40: the last row contains `. pivot`.
- Bucket: needs owner decision (order decided in `shell.md` L12)
- Files: `ui/status_bar.rs`
- Verified by: capture

### SHELL-09  Below 150 columns the project name is not on screen in Traffic and Map
- Severity: minor
- Screen: shell-status-bar, shell-context-line   Sizes: 80x24, 120x40
- Evidence: `shell-context-line/120x40__lens-traffic.txt` and `…__lens-map.txt` last rows have no `◆`; `120x40__lens-findings.txt` has ` 0/0 │ Intercept off │ ◆ example`. The project gives way before any tool hint (`ui/status_bar.rs:19-23`, `:1900-1904`). With several client projects, scope depends on knowing which one is open.
- Skill: Visual Hierarchy and Accessibility (stable labels); Layout › "keep the needed data in view".
- Options: (a) the project keeps its place and one rank-2 hint gives way instead; (b) a short `◆ name` after the lens chip on row 0 when the status row has no room; (c) leave (it is in the terminal title and under any dialog). Recommend (a).
- Acceptance (a): Traffic at 120x40 with data: the last row contains `◆ example`.
- Bucket: needs owner decision
- Files: `ui/status_bar.rs`
- Verified by: capture

### SHELL-10  The compact chord notation is explained nowhere
- Severity: minor
- Screen: shell-status-bar, shell-mode-bar   Sizes: all
- Evidence: hints `M-I ritual`, `M-Sh-A window`, `M-Right view`, `Sh-F9 halt`, `M-; menu`, `^G go to` (`shell-context-line/120x40__lens-apprentice.txt`, `shell-status-bar/80x24__apprentice-chip-running.txt`); help and palette spell the same keys `Alt+I`, `Alt+Shift+A` (`ovl-help/120x40__open.txt` has no `M-`); no legend in `help.rs` (only the macOS Option note, `:521`). A toast in the same row uses the other form: `✓ Sent to Recast #1 · Alt+Shift+R shows it`.
- Skill: Input, Focus, and Editing › "Show a short footer… and a contextual help view"; Visual Hierarchy (meaningful labels).
- Options: (a) one line in help's terminal notes: `^X = Ctrl+X · M-X = Alt+X · Sh- = Shift`; (b) `A-` instead of `M-` in the compact form; (c) leave. Recommend (a), which is a fix-now sized change once approved.
- Acceptance (a): `?`, type `M-`: one row explains the notation.
- Bucket: needs owner decision (chord spelling is app-wide)
- Files: `help.rs` (group 2), `keymap/label.rs` (shared)
- Verified by: capture

### SHELL-11  The same top-left click opens the lens menu at 80/120 and the project picker at 200
- Severity: minor
- Screen: shell-context-line, shell-rail   Sizes: 200x60 against 80x24/120x40
- Evidence: `menu-lens/120x40__open.txt` (click col 3 row 1 → lens menu) against `menu-lens/200x60__chip-click-opens-project.txt`; live at 200: left click → `Traffic › Open project`, right click → `New project… / Open project… / Recent projects / Save project as…`. `shell/rail.rs:284` (`ProjectOpen`), `shell/context_line.rs:1107-1111` (`LensMenu`). From 150 columns `shell.lens_menu` has no click target and no chord (keymap.md §6); the rail rows replace it.
- Skill: Choose the Layout from the Work › "Stable panel roles".
- Options: (a) leave: the rail lists the lenses, the corner is the project; say so in `shell.md`; (b) a left click on the project chip opens the small project menu (as right click does) and not the full picker, so a mistaken click costs one `Esc` and reads as a menu; (c) keep a lens chip right of the rail divider. Recommend (b).
- Acceptance (b): 200x60, click col 5 row 1: a menu with `Open project…` appears, not the picker.
- Bucket: needs owner decision
- Files: `shell/rail.rs`
- Verified by: live run

### SHELL-12  Filled controls show no hover
- Severity: polish
- Screen: shell-hover   Sizes: 120x40 (truecolor and 256)
- Evidence: `shell-hover/120x40__chip.ansi` has 0 cells with the hover background `48;2;42;46;55`; row 0 is byte-identical to the un-hovered line. `…__row.ansi` and `…__status-hint.ansi` have it. `theme/mod.rs:233-237` skips any cell whose background is not `bg` or `surface`, so the lens chip and the active view chip, both click targets, never react.
- Skill: Input, Focus, and Editing › Mouse support.
- Change: a hovered filled control is underlined (what 16 colours and NO_COLOR already do).
- Acceptance: `hx.sh move <n> 3 1`: the `.ansi` of row 0 has SGR 4 on ` Traffic `.
- Bucket: fix now
- Files: `theme/mod.rs` (shared)
- Verified by: capture

### SHELL-13  The Apprentice chip is glued to the pane name
- Severity: polish
- Screen: shell-status-bar   Sizes: 80x24, 120x40, 200x60
- Evidence: `shell-status-bar/120x40__apprentice-chip-running.txt` ` Hits  Apprentice ● T1 · 0 new │ Intercept off`; 80: ` Hits  ● T1 · 0 │ Intercept off`. Two blanks, no `│`, so it reads as one label; every other segment is split by `│`. Chip at `ui/status_bar.rs:1384`.
- Skill: Visual Hierarchy and Accessibility ("stable spacing and labels").
- Change: `Hits │ Apprentice ● T1 · 0 new │ Intercept off`.
- Acceptance: with the Apprentice server running, the last row has `│` before the chip.
- Bucket: fix now
- Files: `ui/status_bar.rs`
- Verified by: capture

### SHELL-14  The exchange line is blank when nothing is selected in Traffic
- Severity: polish
- Screen: shell-exchange-line   Sizes: 120x40, 200x60
- Evidence: `shell-exchange-line/120x40__empty.txt` row 0 ` Traffic  proxy   / filter…       static scope   0 flows │` (nothing after the divider); the Apprentice lens writes `│ Nothing selected` in the same place (`shell-context-line/120x40__lens-apprentice.txt`).
- Skill: empty states say what happened.
- Change: the same muted `Nothing selected` in every lens with an exchange column.
- Acceptance: `--temp` project at 120x40: row 0 ends `│ Nothing selected`.
- Bucket: fix now
- Files: `shell/exchange_line.rs`, `tools/proxy/render.rs` (group 4)
- Verified by: capture

### SHELL-15  Classic shell at 120 columns shows the project name nowhere
- Severity: polish
- Screen: shell-tab-bar   Sizes: 120x40 (classic only)
- Evidence: `shell-tab-bar/120x40__classic.txt` row 0 `   Dashboard  Proxy  …  Oracle  Canary    ›` (no `◆`), last row ` Proxy │ Intercept off   / filter · . pivot · ^R Recast · …` (no `◆`); at 80 the status row has `│ ◆ example`, at 200 the tab bar has it.
- Skill: Responsive Behavior (a middle width must not show less than the narrow one).
- Change: at 120 the status row keeps `◆ example` as it does at 80.
- Acceptance: classic, 120x40: `◆ example` on row 0 or the last row.
- Bucket: fix now (low priority, classic only)
- Files: `ui/tab_bar.rs`, `ui/status_bar.rs`
- Verified by: capture

## Contradicts conventions.md

- §7 "noticed" and capA: "the Held line shows `127.0.0.1:8080` instead of the live listener". Not so: in capA's instance the listener **was** 8080; the `:9001` they compared it with is the demo shop (SHELL-01). Live: Held `proxy 127.0.0.1:45541` = `hx.sh ports`. (Settings and the classic status bar were not rechecked.)
- §1.8: "the key tail is dropped first (`✓ Copied URL` at 80 columns)". The two texts are two different toasts, not a width cut: the first copy of a session says `Copied URL · via terminal (OSC 52)` (info, no glyph) at 80 columns too, later copies say `✓ Copied URL` at 200 columns too (live, three sizes).
- §1.3 says the status row's left is `Tool` or `Tool › Pane` when not in a list; with the rail focused it stays the list's position (SHELL-02).

## Noticed, left alone

- `F9 points` is in the Traffic list's hints at 120+ but `F9` there only toasts `Insertion points apply to a request · focus one` (live, 120x40); `tools/peek.rs:553-565` (group 4, CONV-17).
- `n run` in Jobs' hints in the example project only refuses, and the refusal is an info toast without a glyph (`External tools are unavailable in the example project`, live 80x24) (group 12).
- `/` on Held's Pending pane toasts `Search or filter: not available yet` (live, 200x60) (group 5).
- Copy toast level differs between the first and later copies (info vs success), see above (`clipboard.rs` / `app.rs`, group 18).
- Signals at 80 has no count on row 0 and no pane key in the hints while Oracle is off (group 14).
- The context line's fit runs `build` once per step per frame (`shell/context_line.rs:1527-1560`); not measured.

## Could not verify

- Whether help lists the rail's keys under "Here" when the rail is focused (not run; `[rail]` binds only `space`, the arrows and `Enter` are nav actions).
- Hostile text on row 0 and in toasts: code only (`columns::clean` on crumbs and filter text, `shell/rail.rs:75` "hidden-character safe", toast newline flattening); no hostile capture exists for this group and none was made.
- Warning and error toast colours (`!`, `✗`) in a capture: none was triggered; glyph and colour mapping read in `ui/status_bar.rs:2011-2018`.
- Rail with pinned bench items beyond the visible rows, wheel scrolling of the bench, the `at minimum` cue.
- Real pointer hover timing; kitty-only chords in hints (tmux).

## Extra captures taken

- `captures/before/shell-rail/200x60__nocolor-focus-rail.{txt,ansi}`: rail focused under `NO_COLOR=1`.
- `captures/before/shell-toast/80x24__error-long-cut.{txt,ansi}`: Jobs `n` in the example project at 80 columns. The name is wrong: the toast is info level and fits uncut at 80; the cut form was seen at 60 columns only (live, not saved).
