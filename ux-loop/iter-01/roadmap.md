# UX roadmap, iteration 1

Inputs: `nav-report-keyboard.md` (kbA/B/C, 22+29+21 friction entries), `nav-report-mouse.md` (msA/B/C, 24+21+30), `inventory.md`, and the specs named in the brief. Source read for diagnosis: `hit.rs`, `shell/context_line.rs`, `shell/quick_menu.rs`, `ui/status_bar.rs`, `toast.rs`, `action.rs`.

Conventions in this file:
- Keys are named by **action id**. A chord marked *provisional* must be added to `docs/ux/keybindings.md` §3.11 with its conflicts; the user decides the final layout in one pass. No existing default is reassigned anywhere in this roadmap.
- Every item that adds or changes an interactive feature ends by updating its `docs/ux/<feature>.md` Tutorial checklist and the tour data (`docs/ux/tour.md`, Navigation chapter). That is not repeated per item unless something specific is needed.
- Priority: P0 = a surface or an action cannot be reached or a user loses data; P1 = major friction; P2 = polish.

---

## 1. Diagnosis

### 1.0 Harness artefacts versus real problems (check before reading the rest)

| Finding | What the source does | Class |
|---|---|---|
| Menu letters invisible (F-KA-02, F-KB-01, F-KB-02, F-KC-01, F-MA-08 "bright letters", F-MA-14) | `shell/quick_menu.rs` draws one letter inside the name as `accent` + bold + underline (`letter_at`); a key that is not in the name draws as a leading key cell. Tests assert `BOLD \| UNDERLINED`. | **(c) harness artefact** for colour and underline users. **(b)** for a terminal without underline support and 16-colour/`none`: bold+underline survive in `none`, so only a terminal that drops attributes loses it. Re-test in iter 2 with attributes. Two rows do print a letter in plain text (`k Start the tutorial`, `z cast…`), which confirms it is the style, not the data. |
| Active view word marked by colour only (F-KC-06, F-KC-08, F-MA-08) | `context_line.rs` draws the active view with `UNDERLINED` (spec: underline is the sub-tab cue), attempts strip uses `BOLD \| UNDERLINED`. | **(c)** for the active word. Chip on/off and Scry `Side by side / Unified`, accent swatches, platform tabs `[Firefox]` are separate widgets: **verify in iter 2**; if they use colour only, **(a)** in `none` (see UX-01-07). |
| Focus on list / panes "not shown" (F-KA-01, F-KB-05, F-KB-19, F-KB-21, F-MB-18) | Pane rules use `━ ▸ Title` (focused) and `─ Title` (not): that is character-visible. List focus is the selected row (`▸` plus selection background, reverse bar in 16/none). | Mixed. **(c)** where a selection exists but colour was lost; **(a)** where no row is selected at all (Traffic starts at `0/20`, so there is no cue anywhere) or the pane has no row glyph. See UX-01-07. |
| "Second click dropped" (F-MC-01) | `hit.rs`: a `Button` fires on **every** press regardless of click count (`press_action_for` only special-cases `Label.double`). The tracker's multi-click window is 400 ms, same cell, same target, but that only changes the count, not whether a button fires. | **(c) probably harness timing** (a Cast completes in 0 to 4 ms and the redraw may not have landed; the Ritual `›` target moves as the label width changes, so a re-measured column can miss). Not fixed here; re-test with a 600 ms gap and a redraw wait in iter 2. The moving `›` target is real and covered in UX-01-10. |
| Held "leaves without confirm" (F-KA-10, F-MA-09) | `docs/ux/intercept.md`: nothing leaves until the user acts; the queue persists and the status line says `Intercept on · N pending`. `Leaving denies …` belongs to the Apprentice window only. | **Not a bug.** Deferred (see §3), but a pending count that stays visible is already the design. |
| `Cast group?` / `Follow redirect?` / Tier 2 confirms "missing" (F-KC-12, F-MC-13, F-MC-14, F-MC-05, F-KC-… ) | `recast.md` §498 and §1032: `Cast group?` only when a member is out of scope; `Follow redirect?` only for link-local, metadata or another host. | **Not a bug** for the first two. The Tier 2 start confirm is not specified in `apprentice.md` outside the pending-send queue: **flag to the user**, deferred. |

### 1.1 Root causes

**RC1. The lens and its views are navigable but do not look navigable, and the keyboard has no path to the view menu.**
The lens chip (row 0, col 2) is the only mouse way to change lens at 100–149 columns (no rail), and a collapsed view word (`proxy`) opens a view menu. Neither carries a glyph, underline or hover cue at rest, and there is no `▾`. The action `shell.view_menu` ("Open view menu", `Action::ViewMenu`) exists, but is palette-only with no chord, so Traffic `all / proxy / sockets`, Map `surface / scope / creds`, Signals `oracle / canary`, Jobs `tools / scans` are keyboard-reachable only by palette search or guessed per-tool chords.
Evidence: F-MB-01, F-MA-01, F-MA-23, F-KA-04, F-KB-03, F-KC-15, F-MB-02 (partly), F-KB-29 (Space menu shows `not here` for a thing the node menu offers).

**RC2. Actions whose only path is the command palette, a typing surface.**
Mouse users scroll 20 to 300 notches; keyboard users search by exact word order. Rows that exist only in the palette: Scry mark/compare, Scan with nmap…, Import scan…, Apprentice window, Tier 3 panel, HEXE's browser, recipe Details/Import/Export/Suggest, Mode and Mark rows at 80x24 (no `F8 mode` hint there, no Space row), Recipe view, Variables, Hooks (those two are in Space; reachable).
Evidence: F-MA-03, F-MA-06, F-MB-03, F-MB-16, F-MB-17, F-MC-03, F-MC-22, F-KA-14, F-KB-02, F-KB-04, F-KB-08, F-KC-15, F-KC-03.

**RC3. The palette itself is hostile to the mouse.**
A click on an unselected row only selects it and re-centres the list, so a second click lands on a different row; there is no position indicator and the list wraps. Context menus run on a single click, quick menus and the palette on the second, which is inconsistent.
Evidence: F-MC-02, F-MC-17, F-MB-17, F-MA-06.

**RC4. Hints vanish exactly when a mouse user needs them.**
A toast replaces the whole right side of the status line (`toast.rs`, `status_bar.rs` `all_hints = if toast.is_none()`), including `^G go to`, `^P palette`, `Space menu`. Toasts are stale (outlive the event and the lens), cannot be clicked, and `Recording the example session…` / `Loading plugins…` hold the line for seconds. At 80 columns the lower-priority hints (`F8 mode`) drop whole.
Evidence: F-MA-11, F-MA-18, F-MB-05, F-MC-09, F-KB-22, F-MB-08, F-MA-10 (copy gives no visible feedback), F-MA-03.

**RC5. An opened exchange is a dead end for mouse users.**
Clicking the rail's Traffic or Go › Traffic while already in Traffic does not leave the open exchange; the only way back is the `Esc back` hint, which disappears when the response pane is focused. Related: `v close peek` is correct, but `Esc back` is not a target.
Evidence: F-MA-02, F-MA-16 (tutorial restart over an open exchange).

**RC6. Selection and focus cues are incomplete in places (real problem, not only colour).**
No row is selected when the Traffic list opens, so there is no cue at all and `ctrl+r` answers `Nothing to send`. Several panes draw no per-row glyph: finding detail rows, export/scope form fields, canary list and hits, scan Issues rows, Map card rows (both tree and card then show `▸`). Tab order in Findings varies and moves focus into a text editor. Cast Settings `sel` reads the last pane `tab` passed, and `esc` returns focus to Response. Group dialog tab order has no visible marker and no hints.
Evidence: F-KA-01, F-KB-28, F-KB-05, F-KB-12, F-KB-13, F-KB-15, F-KB-19, F-KB-21, F-MB-18, F-KC-10, F-KC-11, F-KC-18, F-KC-19(partly), F-KA-22.

**RC7. Menus change under the pointer and carry the wrong identity.**
Pivot rows load asynchronously and push rows down (`The menu changed · click the row again`); selection adds a Pivot section that shifts every row by 4. Column and item menus are titled `Pivot · request #N`, the header menu opens only on some header cells, a panel menu is drawn far from its panel, and menus have no letter jump.
Evidence: F-MA-04, F-MA-05, F-MB-07, F-MC-11, F-MC-25, F-KC-21, F-KB-04, F-KB-07, F-KA-20.

**RC8. Keyboard and mouse parity gaps in single widgets.**
Keyboard-only: Traffic header (column) menu (F-KA-05, F-KB-17), tutorial callout buttons (F-KA-08), editor view words brief/raw/hex/render (F-KA-07), Recast tab menu (F-KC-12), Apprentice `about` (F-KC-03), Settings section letters after the field takes focus (F-KA-15), convert submenu without letter jump (F-KA-20).
Mouse-only: Oracle backend choice (F-MB-12), Ritual payload type `‹ ›` (F-MC-18, F-MC-01 partly), canary label prompt with no buttons (F-MB-13), Tier 3 tabs and outside-click (F-MC-07), Cast Settings 3-cell tabs (F-MC-29), Map param card on single click and at 80x24 peek rows (F-MB-02), Settings checkbox label (F-MA-12), Mark rows over the rail bench (F-MC-16, F-KC-18), toast not a link (F-MB-08).

**RC9. Real defects (not navigation).**
- Enter or double-click on a not-set `CVSS` row **writes** a default vector, changes severity and CVSS version (F-KB-14, F-MB-09).
- Ritual `F4` → `Replace 6 results?` → start → out-of-scope confirm → `Esc`: the old results are already gone (F-KC-07). Data loss.
- Findings `m merge` goes straight to `Delete F-4 now?` with no choice among duplicates (F-KB-16).
- Undefined `{{foo}}` sent literally without a notice (F-KC-09).
- Layout and text: Settings › Keymap status line overlaps (F-KA-11), stray `▀` column in Map peek at 80x24 (F-KB-25), Space band narrower than the screen so panes show through (F-MA-07), Scope view first draw missing `Include (N)` (F-MB-06), quit dialog cut (F-MA-22, F-KA-12), browser reset dialog cut (F-KB-26), Findings detail choices cut at 80x24 (F-KB-26, F-MB-20), Comparer toolbar duplicate `Modified` (F-MC-26), `▎` change mark one redraw late (F-MC-12), `v show` vs `v hide` (F-KA-16), Forget dialog lists Enter twice (F-KA-21), read-only message toasts instead of opening Space menu / help (F-KA-03).

**RC10. Dead ends that explain nothing, and stale classic wording.**
Apprentice `[ Start ]` in the example project offers a button that only toasts; Oracle cannot be switched on without a restart; Jobs `+ Run a tool` toasts in the example; credentials form opens when the keychain is unavailable; Map filter shows a blank tree until Enter; Scope with 0 rules is blank. Lens-shell text still names classic tools (`Proxy › HTTP history`, `Logger`, `Select one in HTTP history`, `Proxy #6 · response`, Map help names `Site map`).
Evidence: F-KC-04, F-MC-04, F-KB-18, F-MB-12, F-KB-23, F-MB-14, F-KB-10, F-KB-09, F-KB-11, F-KB-24, F-KA-13, F-MA-20, F-KC-20, F-KB-08.

**RC11. Tutorial surfaces did not appear (verify).**
First-visit tours and live tips never showed in Full or Tips mode (F-MA-17, kbA live-tip, kbA first-visit-tour). Not diagnosed: may be a precondition (example project, `[tutorial] mode`) or a real defect. Queued as a verification item.

### 1.2 Real bugs versus navigation friction

Real bugs (fix regardless of navigation): CVSS silent write, Ritual results dropped before the confirm, merge → Delete wording, undefined `{{var}}` silence, and the layout defects in RC9.
Everything else is navigation or discoverability friction.

---

## 2. Roadmap items

Fits one implementation pass: **P0 ×5, P1 ×7 = 12 items**, then P2 list.

### P0

#### UX-01-01 · P0 · Make the lens chip and collapsed view words look and behave like controls
- **problem**: At 100–149 columns (no rail) the lens chip is the only mouse route to every other lens, and a collapsed view word opens the view menu; neither is marked. Mouse testers found them only by guessing. In the sockets view the same word switches directly while in proxy it opens a menu. (F-MB-01, F-MA-01, F-MA-23; every mouse "way back = 2 clicks" depends on it.)
- **change**:
  1. The lens chip is drawn ` Traffic ▾ ` (chip text, then `▾` in `text_muted`; `accent` while hovered). With a rail the chip is absent as today.
  2. A collapsed switcher's active view word is followed by `▾` (same style). A switcher that shows all views inline (80 columns) carries no `▾`.
  3. Both get the hover cue the spec already uses for labels (underline in 16-colour/`none`, `hover` background otherwise).
  4. Clicking a view word in the **sockets** or **all** view opens the same view menu as in proxy (no direct switch). Clicking an inline (not collapsed) view word still switches directly.
  5. Chip and view menus list the active row with `▸`.
- **consistency rule**: *Anything on the context line that opens a menu ends in `▾`; anything that switches directly has none.* Applies to chips like `+ Run a tool`, `[ ⋯ ]` (already a glyph) and recast tab chip.
- **acceptance criteria**: (a) a mouse-only tester reaches Map, Findings, Signals, Jobs from Traffic at 120x40 in 2 clicks, with discovery `visible` (not trial-and-error); (b) the same tester reaches Traffic `all` and `sockets` in 2 clicks, visible; (c) a plain-text capture of the context line at 120 columns shows `▾` after the chip and after the collapsed view word; (d) hover over each shows a cue.
- **touches**: `shell/context_line.rs` (chip/switcher parts, `Part::new` hit targets), `shell/lens.rs`, `docs/ux/shell.md` L-list (context line §1–§2), snapshots under `shell/snapshots`.
- **risk**: two columns wider on the chip; give-way order unchanged (the `▾` belongs to the unit it marks). Snapshots change. No keybinding change. Spec: adds a glyph to shell.md "Context line" slots 1–2; update the spec in the same commit.

#### UX-01-02 · P0 · Keyboard path to the view menu and to column (header) menus
- **problem**: No key switches views inside a lens (Traffic, Map, Signals, Jobs). `shell.view_menu` exists but only in the palette. The Traffic and Findings column menus (sort, show or hide columns) have no keyboard route at all. (F-KA-04, F-KA-05, F-KB-03, F-KB-17, F-KC-15, F-KB-29.)
- **change**:
  1. Give `shell.view_menu` a binding and a visible row: Space menu row **`View ▸`** (letter taken from the name, assigned by `assign_keys`, shown highlighted), Go menu none, status-line hint `<shell.view_menu> view` whenever the lens has more than one view. *Provisional chord:* `f7`, fallback `alt+v` (add both to §3.11 with conflict check: plain F7 is "user-free" per CLAUDE.md; `alt+v` against editor-find-next candidates).
  2. The view menu lists every view of the lens with the active one marked `▸`, each row with its own letter (menu `assign_keys`), and for Map also `Scope` and `Credentials`.
  3. New action **`list.column_menu`** ("Columns and sort…"), opens the same column menu a header right-click opens, for the focused column or the first one; reachable from the list's context menu (`Shift+F10` row), the Space menu `Act on` section, and the palette. *Provisional chord:* `shift+f6` (F6 is `render` cycle; check) with no Alt fallback needed. The menu title is the column name (`Status ▾ sort / show / hide`), not `Pivot · request #N`.
  4. Map Space menu: `o run ▸` row says `not here` only when truly unavailable; use the node menu's availability (F-KB-29).
- **consistency rule**: *Every lens with more than one view has a key, a Space row and a hint that open its view menu; every list with a header has a keyboard route to the header menu.*
- **acceptance criteria**: keyboard-only tester reaches Traffic `all`, `sockets`, Map `scope`, `creds`, Signals `canary`, Jobs `scans` in ≤3 actions each via a visible hint; opens the Traffic column menu in ≤2 actions; the status line at 120x40 and 80x24 shows the view hint on those lenses; help and palette list both actions with live bindings.
- **touches**: `action.rs` (`ViewMenu`, new `ColumnMenu`), `keymap/` defaults and `[global]`/`[list]` tables, `shell/space.rs` (rows), `ui/status_bar.rs` (hint), tools' `header_menu` (`tools/proxy/mod.rs:1855`, `tools/logger/mod.rs:1722`, `tools/findings/mod.rs:3162`), `docs/ux/keybindings.md` §3.11, `docs/ux/menu-layout.md`.
- **risk**: New provisional chords `f7`/`alt+v`/`shift+f6` (conflict check required; no existing default reassigned). If the user leaves them unbound the Space row and hint still work, so nothing depends on the chord. **Tutorial**: Navigation chapter gains a Press step `{shell.view_menu}`; first-visit tip for a lens with several views.

#### UX-01-03 · P0 · An opened exchange can always be left by mouse and by "go to this lens"
- **problem**: Rail Traffic, Go › Traffic and the lens chip do nothing while an exchange is open; `Esc back` is the only way and its hint disappears when the response pane is focused. A restarted tutorial also lands in an open exchange. (F-MA-02, F-MA-16.)
- **change**:
  1. Selecting the lens you are already on (rail row, Go row, chip menu row, palette `Go to …`) **pops that lens to its top state** (closes the exchange / peek / drilled view) instead of doing nothing. Toast-free.
  2. The exchange line (top row of an opened exchange) starts with a clickable `‹ back` label bound to the same action as Esc (`navigation.cancel`/`shell.exchange_close`, whichever exists in `action.rs`), tooltip hint `Esc`.
  3. `Esc back` stays in the status hints in **every** focus state of the exchange (it is `never shortened` per spec, including with the response pane focused).
  4. Tutorial `Start over` first closes any open exchange.
- **consistency rule**: *Re-selecting where you are returns to that place's top; every drilled-in state shows a clickable `‹ back` on its top line and the Esc hint in the status line.*
- **acceptance criteria**: from an opened exchange (any pane focused) a mouse-only tester returns to the list in 1 click, discovered visibly; the same via rail, Go menu and chip; keyboard `Esc` unchanged.
- **touches**: `shell/exchange_line.rs`, `shell/app_rail.rs`, `shell/app_quick.rs` (go-menu actions), `ui/status_bar.rs` (hint priority), `tutorial/` restart path.
- **risk**: re-selecting the same lens used to be a no-op; users who press it by accident lose the opened exchange (low cost, Esc equivalent). Spec note in `shell.md` L-list (exchange) and `menu-layout.md` §mouse-parity.

#### UX-01-04 · P0 · Real defects that lose data or mutate silently
- **problem**: (a) Enter on a not-set CVSS row writes a default vector and changes Severity; (b) Ritual `F4` clears the old results before the user answers the out-of-scope confirm; (c) `m merge` on a duplicate asks `Delete F-4 now?`; (d) `{{undefined}}` is sent literally with no notice. (F-KB-14, F-MB-09, F-KC-07, F-KB-16, F-MB-11, F-KC-09.)
- **change**:
  1. CVSS: Enter or double-click on `CVSS … not set` opens the editor **without** writing; the vector, version and severity change only when the user picks a metric or confirms (`Esc` leaves the finding as it was). Add a regression test per finding field.
  2. Ritual: results are replaced only after every confirm has been answered yes (replace → scope → start); `Esc` anywhere leaves the old results.
  3. Merge: `m` with one duplicate opens `Merge evidence into F-N?` (`[ Merge ]` / `[ Cancel ]`, Cancel default) naming the target; with several, a menu of candidates first. The word `Delete` appears only for the follow-up question about removing the now-empty duplicate and is a separate confirm.
  4. A request containing `{{name}}` with no definition shows the existing `! {{name}} not filled` header warning and asks nothing else (parity with a defined-but-empty variable); no behaviour change to bytes.
- **consistency rule**: *Opening an editor is never a write; a destructive confirm never runs before the earlier confirms in its chain; a button's label names what it does.*
- **acceptance criteria**: each defect has a regression test and is replayed by the qa-tester: finding unchanged after opening and cancelling the CVSS editor; Ritual results intact after `Esc` at the scope confirm; merge shows `Merge…` wording; undefined var shows the warning before cast.
- **touches**: `tools/findings/` (CVSS row), `tools/ritual/` start path, findings duplicate merge, `tools/recast/render.rs` (header warning), tests.
- **risk**: none to bindings. Behaviour change in Ritual start sequencing is the one to double-check against `ritual.md`.

#### UX-01-05 · P0 · No action is palette-only: Space menu, node menu and hints cover the gaps (including 80x24)
- **problem**: Mode and Mark rows, Scry, Scan with nmap…, Import scan…, Apprentice window, HEXE's browser, recipe Details/Import/Export/Suggest and Recipe view were reachable only via the palette; at 80x24 `F8 mode` is dropped from the status line and the Space menu has no Mode row, so insertion points, mark rows and resize panes need ~30 wheel notches. (F-MA-03, F-MA-06, F-MB-03, F-MB-16, F-MC-03, F-MC-22, F-MC-27, F-KC-15, F-KA-14, F-MB-17.)
- **change**:
  1. Space menu: add rows **`Mode ▸`** (opens the Mode menu, all widths), plus on the matching lenses: `Compare (Scry) ▸` (Mark response as A, Compare with A), `Scan with nmap…`, `Import scan…` (Map), `Apprentice window`, `Browser…` (Settings › Browser's launch, wherever it is), `Recipe…` rows (Details, Import, Export, Suggest, Share) in Transmuter. Same rows appear in the lens's node/row context menu where an object is selected. Letters come from `assign_keys`.
  2. Status line at 80x24: when `F8 mode` would drop, keep the hint `Space menu` (already kept) and make the Space menu's first section `Mode` so the mode menu is ≤2 actions away. Never rely on a hint that a width drops without an equivalent row.
  3. Make the `M-Sh-A window` text in the Apprentice inbox/status a clickable label (action `apprentice.toggle`).
  4. The share row opens a dialog `Share string` showing the string (read-only, `[ Copy ]` `[ Close ]`) instead of copying invisibly; the toast stays.
- **consistency rule**: *Every `Action` is reachable from a visible menu row for the object it acts on; the palette is for search, not for discovery. A hint dropped for width must have its Space-menu row.* Add a test that walks the action list against Space/context menu rows with a documented allow-list for palette-only actions.
- **acceptance criteria**: at 80x24, mouse-only: Mode menu in ≤2 clicks; Scry mark+compare in ≤4 clicks without the palette; nmap scan and import scan in ≤3; Apprentice window ≤2; keyboard-only: same rows discovered via Space menu in ≤3 actions.
- **touches**: `shell/space.rs`, `menu/` builders (`tools/target/services/menu.rs`, proxy/logger row menus), `ui/status_bar.rs`, `apprentice/`, `tools/transmuter/` (recipe menu, share dialog), tests for the action-coverage list.
- **risk**: Space menu grows; rows are context-filtered so it stays short, and `shell.md` §Space menu composition must be updated (a **spec change**: Space menu's content is currently specified by section; add the new rows there). No key change.

### P1

#### UX-01-06 · P1 · A toast never hides the anchor hints; stale toasts clear; toasts can act
- **problem**: `toast.rs`/`status_bar.rs` replace the entire hint area for ~3–5 s, so the mouse user's targets (`^G go to`, `^P palette`, `Space menu`) vanish; startup text and `Loading plugins…` hold it for seconds; toasts outlive the lens change and the event; `Copied URL` shows nothing. (F-MA-11, F-MA-18, F-MB-05, F-MC-09, F-KB-22, F-MA-10, F-MB-08.)
- **change**:
  1. The status line right side is laid out as: toast (truncated with `…`, min 24 cells) then the three **anchor hints** (`^G go to`, `^P palette`, `Space menu`/`M-; menu`), which are never replaced by a toast. Other quick-action hints still give way to a toast.
  2. Startup/progress states (`Recording the example session…`, `Loading plugins…`) are an indicator at the left of the status line, not a toast.
  3. A toast with a "goes there" hint (`Alt+Shift+F goes there`, `Alt+Shift+R shows it`) becomes a clickable label bound to that navigation action. Hint text uses the live key placeholder.
  4. Toasts clear on lens change and when the event they describe ends (`Scanning…` toast clears at scan end; creds error clears on leaving the view). Copy, Copy URL, Copy as… always toast `Copied …` (the OSC 52 note stays).
- **consistency rule**: *Anchors never move; a toast is information, never the removal of a target; a toast that names where to go is a link.*
- **acceptance criteria**: during any toast the three anchor hints stay clickable (verified by a hit-map test at 80 and 120 columns); `Created F-1` toast click opens Findings (1 action); copy shows a toast every time; stale toast absent after changing lens.
- **touches**: `toast.rs`, `ui/status_bar.rs` (`toast_forms`, `all_hints`), `app.rs` (startup progress), call sites that raise long-running toasts, `docs/ux/shell.md` Part 3 toasts.
- **risk**: **Spec conflict**: shell.md Part 3 and `toast.rs` say "a toast replaces the quick-action hints"; this keeps three of them. Update the spec with the reason (mouse reach). 80-column budget: toast min width 24 plus three hints (~34) fits; below 64 columns the `M-; menu` hint gives way first.

#### UX-01-07 · P1 · Every pane shows where the cursor is, and one thing has focus
- **problem**: No row is selected when Traffic opens (`0/20`), so there is no focus cue and `ctrl+r` says `Nothing to send` (F-KA-01, F-KB-28). Panes without a row glyph: finding detail, forms (Export, scope rule), canary list and hits, scan Issues rows (and the Issues pane shows another task's rows), Map card vs tree both showing `▸` (F-KB-05, F-KB-13, F-KB-19, F-KB-21, F-MB-18). Findings Tab order varies and lands in an editor (F-KB-15). Cast Settings `sel`/`esc` focus (F-KC-10). Group dialog Tab order and hints (F-KC-11). Rail cursor invisible (F-KC-18). `+` overwrites the comment `*` in Mark rows (F-KA-22). Colour-only chips and toggles (F-MA-08, verify first).
- **change**:
  1. The Traffic list selects the **newest row** when it first shows rows and the user has not moved (so `▸` and `ctrl+r` work); a new row arriving later never moves the selection.
  2. Rule: every list-like pane draws `▸` on its cursor row, and in the unfocused pane the glyph is `text_muted` (existing L6 rule extended to Detail rows, Evidence, canary list/hits, scan Issues, Map card rows, form fields, bench items, extensions Details).
  3. Form fields (Findings detail, Export, scope rule, Group dialog buttons) draw `▸` before the focused field/button and the status line shows that form's hints (`Tab next · Enter … · Esc`) .
  4. Map card: when focus is in the card the tree's `▸` turns muted; header rule moves `━ ▸` to the card.
  5. Scan Issues pane header names its task (`Issues (6) · #3`) and follows the selected task.
  6. Findings `Tab` order is fixed: list → Detail → Viewer → list; the Description editor is entered only with Enter. New finding title: placeholder selected so typing replaces it.
  7. Cast Settings `sel` shows the selection of the pane focus came from; `esc` returns there.
  8. Mark rows marker `+` takes its own column, never the comment `*` cell.
  9. Binary on/off controls (chips, Scry Side by side/Unified, platform tabs, accent swatches) get a glyph in `none` and 16 colours (`[x]`/`[ ]` or `▸`/`●`), following the L6 table.
- **consistency rule**: *One cursor glyph per list-like pane; exactly one focus cue on screen; state is never colour alone.*
- **acceptance criteria**: plain-text capture after start shows `▸` on a Traffic row and `Ctrl+R` sends it; every pane in the report's list passes a screen test "has exactly one focused pane rule and one `▸` per pane"; Findings Tab sequence is stable over 10 repeats; qa-tester reports no `focus-unclear` for these surfaces in iter 2.
- **touches**: `tools/proxy` and `tools/logger` list init, `tools/findings/`, `tools/canary/`, `tools/scanner/`, `tools/target/surface/`, `tools/recast/` cast settings, `dialog.rs`, `shell/rail.rs`, mark-rows rendering, `docs/ux/theme.md` §5 and `shell.md` L6.
- **risk**: Auto-selecting row 0 changes the peek/preview shown on start (the preview now shows the newest exchange). That is a behaviour change to confirm with the user; the alternative is a muted `▸` on a "no selection" placeholder. Findings Tab order changes an existing sequence.

#### UX-01-08 · P1 · Menus are stable under the pointer and say what they are
- **problem**: Pivot rows load late and push rows down, so a click lands on a separator or says `The menu changed · click the row again`; selection adds a Pivot section (+4 rows); column menu titled `Pivot · request #11`; item menu titled `Pivot · request #6`; right-click header cell gives row menu vs column menu depending on the cell; panel menu drawn at the top-left. (F-MA-04, F-MA-05, F-MB-07, F-MC-11, F-MC-25, F-KC-21, F-KB-04, F-KB-07.)
- **change**:
  1. Menus reserve a fixed-height `Related` section with a muted `loading…` row from the first frame (the section already exists as a header); the later fill replaces rows **in place** and never moves rows above it. Any row above the pivot section keeps its position.
  2. Pivot rows live below the object's own actions, never above them (menu-layout §7.2 says "first section": this is a **spec conflict**, see below). If the user wants them first, reserve a fixed number of rows instead.
  3. Titles: row menu `#4 GET /account`, column menu `Status`, Comparer item `#1 · <label>`, finding `F-1`. `Pivot ·` appears only on the section header.
  4. A right-click anywhere on the header row opens the column menu; a right-click on a row opens the row menu.
  5. Disabled rows are drawn `text_disabled` with a trailing `·` reason and are skipped by arrows (existing), so counted `down` presses work: add `PgDn/Home/End` and letter jump (`assign_keys` letters) to every menu.
  6. A context menu opened by keyboard anchors at the focused row/panel, not top-left.
  7. A menu that cannot show all rows keeps `▾ N more` and scrolls with the wheel.
- **consistency rule**: *A menu never reflows rows the user could already aim at; it is titled with the thing it acts on; every menu has letter jump.*
- **acceptance criteria**: a mouse tester clicks a row on the first try (0 `The menu changed` answers in 20 trials with the pivot loaded late — test via a delayed engine fake); a keyboard tester reaches any row of a 14-row submenu in ≤3 keys by letter; titles match the list above.
- **touches**: `menu.rs`, `menu/`, `AppState::open_menu`/`refresh_menu`, `menu::pivot_entries`, `ui/menu.rs`, tool menu builders.
- **risk**: **Spec conflict**: `menu-layout.md` §7.2 and CLAUDE.md (M9b) say the pivot popup is "the context menu's first section". Keep the content, but placing it after the object's own actions (or reserving height) is needed for stable aim; flag to the user, with the reserve-height alternative that keeps today's order. No keybinding change.

#### UX-01-09 · P1 · Keyboard parity for widgets only the mouse could drive
- **problem**: Tutorial callout buttons (`[ Show me ]`, `[ Back ]`, `[ Skip ]`, tour `[ Don't show again ]`), the editor view words (brief/raw/hex/render), Recast tab menu, Apprentice `about` menu, Settings section jump after a field takes focus, Scry toggles (Request/Response, Words/Bytes, Side by side/Unified), recipe view toggle. (F-KA-07, F-KA-08, F-KA-15, F-KC-03, F-KC-12, F-KC-15, F-KA-03.)
- **change**: add actions with palette rows, Space menu rows and hints; each chord below is *provisional* and listed in §3.11 with conflicts:
  - `tutorial.back`, `tutorial.skip` (and `tutorial.show_me` if distinct from next) bound only in the `[tutorial]` context; the callout draws `<key> back · <key> skip` from the live keymap; `tip.dismiss_forever` already exists (default still open per the CLAUDE.md decision).
  - `message.view_next` / `message.view_prev` (brief → raw → hex → render) in the editor/message contexts; `alt+r` stays raw. Status hint shows `<message.view_next> view`.
  - `recast.tab_menu` (opens the Recast tab menu: Rename, Duplicate, Close, Close others, Group…) from the Space menu and palette; hint on the Recast context line chip.
  - `apprentice.about` (the `about` menu) reachable by Tab to the line and Enter, plus a Space row.
  - Settings: `left`/`esc` in a section's fields returns to the section list (and the section letters work there); the status line says so.
  - Scry overlay: `r`/`w`/`s` toggles drawn with their letters in the hint line (in-overlay hint already exists; add the toggles).
  - A read-only opened message keeps `space`→Space menu and `?`→help (or shows both chords in its toast); no `Read-only message` toast for keys that are global.
- **consistency rule**: *Every button or word that can be clicked has an action id, a palette row and, if it appears more than once a session, a key shown in the text from the live keymap.*
- **acceptance criteria**: keyboard-only tester completes every tutorial step (including `[ Back ]`/`[ Skip ]`) without Tab-ing into panes beneath; view words changed in ≤2 keys; Recast tab menu in ≤3; `?` and Space work in a read-only message.
- **touches**: `tutorial/`, `ui/tutorial.rs`, `action.rs`, keymap defaults and `[tutorial]`/`[editor]`/`[recast]` contexts, `apprentice/app_window.rs`, `config/settings.rs` UI, `scry/`, `docs/ux/keybindings.md` §3.11, `docs/ux/tour.md`.
- **risk**: new provisional chords only (names, not keys, in the spec; user decides). F-KA-03 contradicts `help` listing `?` as global: fix the code, not the help.

#### UX-01-10 · P1 · Mouse parity for widgets only the keyboard could drive
- **problem**: Oracle backend `[none] interactsh hexe-oracle` ignores clicks; Ritual payload Type `‹ ›` (`‹` inert, `›` does not wrap, target moves with the label); canary `New canary label:` bottom line vanishes on any click; Tier 3 panel tabs inert and outside-click does not close; Cast Settings tabs 3 cells wide; Map param card needs a double-click, and at 80x24 peek rows do not open; Findings Status/Severity choices only select the row (single click), with the menu appearing far below on double-click; Settings label click does not toggle; Mark rows over the bench; first click on a pane button only focuses the pane. (F-MB-12, F-MC-18, F-MB-13, F-MC-07, F-MC-29, F-MB-02, F-MB-10, F-MA-12, F-MC-16, F-MC-01, F-MA-12.)
- **change**:
  1. Choice rows (Settings enum fields, Findings Status/Severity, Ritual Type) draw each choice as its own click target; a click on a choice sets it (Findings: opens the status menu **anchored under the row**, not 7 rows below); `‹ ›` wrap, and a click on the label opens a menu of all values.
  2. Settings: clicking a checkbox's label toggles it; the first click on a button inside an unfocused pane both focuses the pane and runs the button.
  3. The canary prompt is a framed dialog `New canary` with `[ Create ]` `[ Cancel ]`; same for rename.
  4. Tier 3 panel: tabs are `Tab(i)` targets; a click on the backdrop closes it like the Apprentice window.
  5. Cast Settings tabs are drawn with 1-cell padding (`‹ sel ›`, ≥5 cells each); they drop to initials only below 70 columns.
  6. Map: a single click on a Params/URLs row in the card or the peek opens it (a single click selects, Enter or a second click on an already-selected row opens: use the same rule as menu rows).
  7. Mark rows over the rail bench: a click on a bench item in Mark mode marks it; `Space` marks in the rail too.
  8. Disabled entry points show why before the click: `[ Start ]` in the example project is drawn disabled with `not in the example project · open your own project`; `+ Run a tool` the same; the credentials `+ Add` is disabled with the keychain reason; Oracle off offers `[ Turn on… ]` that opens Settings › Oracle's backend choice directly.
- **consistency rule**: *Click = same result as the key. A value row is clickable per value; a disabled button says why in place; a mode change from a click is never silently cancelled by the next click.*
- **acceptance criteria**: mouse-only tester turns Oracle on to the consent dialog in ≤6 clicks (no restart needed for the consent step; if the restart rule stays, the dialog says so before saving), sets a Finding status in 2 clicks, creates a canary with `[ Create ]`, closes the Tier 3 panel by outside click, opens a Map param card from the peek at 80x24.
- **touches**: `tools/oracle`, `config/settings.rs` and the Settings view, `tools/findings/` detail rows, `tools/ritual/` payloads, `tools/canary/`, `apprentice/` Tier 3 panel, `tools/recast/` cast settings, `tools/target/surface/`, rail mark mode, `hit.rs` only if a new `HitTarget` is needed (prefer `Button`/`Tab`).
- **risk**: Oracle on without restart is an engine change; if not feasible, ship the dialog text and the direct jump. None to bindings.

#### UX-01-11 · P1 · The palette works with the mouse
- **problem**: A click on an unselected row only selects it and re-centres the list, so the next click hits another row; the list wraps with no position indicator; quick menus need two clicks while context menus need one. (F-MC-02, F-MC-17, F-MB-17, F-MA-06.)
- **change**: palette and every quick menu run a row on the **first click** (press-release inside the row, already `ReleaseButton`/`PaletteRow` machinery), selection follows hover; the list never re-centres on a click; a `n/N` position and a `▴ ▾` scroll hint sit on the top-right border; category headers (Navigation, Tools, …) are clickable chips that jump to the group; no wrap at the ends of the wheel scroll.
- **consistency rule**: *One click runs a row in every menu, palette included; hover is the preview.*
- **acceptance criteria**: any palette row is run with exactly 1 click after scrolling to it; a category chip reaches Tools in ≤2 clicks; `Wipe …`-class destructive rows keep their own confirm.
- **touches**: `palette.rs`, `ui/overlay.rs`, `hit.rs` (`HitTarget::PaletteRow`), `shell/quick_menu.rs`.
- **risk**: Safer rows must never run on a stray click: only the existing confirm gates protect them; the palette already asks before destructive actions (check the list in code review).

#### UX-01-12 · P1 · Dead ends say why and what to do, in lens-shell words
- **problem**: Apprentice `[ Start ]` offers a button that cannot work in the example; Map filter shows a blank tree until Enter and Scope with 0 rules is blank; credentials form opens with the keychain unavailable and errors only at Enter, cut off; Dashboard says `No tasks yet` after a scan; copy still names classic tools. (F-KC-04, F-MC-04, F-KB-09, F-KB-10, F-KB-11, F-KB-24, F-KA-13, F-MA-20, F-KC-20, F-KB-08, F-KA-12.)
- **change**:
  1. Empty states use the shell.md copy table pattern: *what this is · the next step · its key from the live keymap*. Add: filter with no match shows `No matching rows · Esc clears` while typing; Scope with 0 rules shows `No scope rules yet · + Include adds one`; Dashboard counts scan tasks (reads the same store as Jobs › scans).
  2. Disabled-with-reason (see UX-01-10 #8) for Start, Run a tool, credentials.
  3. One copy pass: lens names replace classic names in lens-shell text (`Traffic` for `HTTP history`/`Logger`, `Map` for `Site map`/`Target`, `Findings`, `Jobs`) using the single lens-name table; the lens shell never prints `Proxy ›` or `Logger`.
  4. One proxy-address source: the listener the proxy actually bound; dialogs and rail print the same string; quit dialog text wraps instead of cutting (`(t…`).
- **consistency rule**: *Every empty or blocked state answers "what is this, why is it empty, what next" in one line; every name comes from one table.*
- **acceptance criteria**: no `focus-unclear`/`dead-end` for the listed surfaces; grep of lens-shell strings for `HTTP history`, `Logger`, `Site map` returns only classic-shell code paths; the address printed by the context line, rail, quit and switch dialogs is identical in a test.
- **touches**: `shell/lens.rs` (name table), `tools/*/empty.rs`-style strings, `dialog.rs`, `startup/`, `tools/dashboard`.
- **risk**: copy snapshots change; classic shell strings must stay (L-spec: classic renders as before).

### P2 (not in this pass's must-ship set)

- **UX-01-13 · P2** Layout-break pass at 80x24 and 72/79/62 columns: Findings detail choices wrap, Settings Keymap status overlap, stray `▀` in Map peek, Space band full width, Scope first draw heading, Comparer toolbar duplicate `Modified` and lost legend, Recast stacked Cast Settings pane at 79, `[ + New ]` dropping, Ritual progress bar and `auto length` at 80, `▎` mark redrawn the same frame, `Transmuter` panel menu placement. (F-KA-11, F-KB-25, F-KB-26, F-MA-07, F-MB-06, F-MB-20, F-MC-12, F-MC-19, F-MC-26, F-MC-28, F-MC-30, F-KC-21.)
- **UX-01-14 · P2** Small copy/consistency fixes: `v show`/`v hide` mismatch (F-KA-16), Forget dialog lists Enter twice (F-KA-21), `new` vs `Enter` meaning across New Cast and Quick Cast from file forms (F-KC-14), Ritual Send toast gets the `Alt+Shift+R shows it` style hint via placeholder (F-KC-02), `Alt+Shift+I` goes to Held (**do not rebind**; hint the live key in the toast), palette ranking and word order (`save project`, `column folded`) via token-set matching (F-KA-14), body-search placeholder (F-MA-21), `[ Start ]` for three tutorial choices relabelled by choice (F-MA-19), `(best guess)` vs `(detected)` (kbA terminal-choice), Target field opens with URL selected: show it selected and say `typing replaces` (F-KC-08).
- **UX-01-15 · P2** Verify (no change yet): first-visit tours and live tips never appeared (F-MA-17, kbA); decide after a precondition check whether the tutorial-data/anchor test misses it.
- **UX-01-16 · P2** Mouse "double-click needed" rules: settle the Findings, Map card and CVSS rows on the single-click-selects, second-click-on-selected-opens rule in one table in `interaction.md` (partly done in UX-01-10).

---

## 3. Out of scope and deferred

| Finding | Why |
|---|---|
| F-KA-10, F-MA-09 (Held leave confirm) | Per `intercept.md` nothing leaves until the user acts; pending stays in the queue and `N pending` is a clickable target. Only the Apprentice window denies on leaving. Not a defect. |
| F-MC-13, F-MC-14, F-KC-12 (`Cast group?`, `Follow redirect?` confirms) | Per `recast.md` they appear only for out-of-scope members and risky hops. A single `[ Cast ]` has no scope check by the design note §11.1 (owed to a small item): note for the user, not changed here. |
| F-KC-05 (Tier 2 start confirm) / F-MC-05 | `apprentice.md` specifies a confirm for pending sends, not for starting Tier 2. Needs the user's decision; deferred. |
| F-KA-02 and the other "menu letters invisible" entries | Harness artefact (accent+bold+underline in source). Re-check in iter 2 with attributes. |
| F-MC-01 (second click dropped) | Source: buttons fire on every press; likely timing. Re-test in iter 2. The moving `›` target is in UX-01-10. |
| F-KA-12 (proxy address differs per screen) | Partly **in scope** (UX-01-12 #4). The sockets empty-state and Held `8080` may be a different listener; confirm in iter 2. |
| F-KB-22 / F-MB-05 stale toasts | In scope (UX-01-06). |
| n/a surfaces: WebSocket rows, Oracle live interactions, external-tool runs (nmap, ffuf, nxc), keychain credentials, browser launch, Apprentice cards, local-model driver, recast in-flight/not-sent, scan cancel | Need installed tools, a display, a keychain, an MCP client or a model; no friction recorded. Ask for a tool-equipped harness profile in iter 2. |
| `text-input-required` (canary rename/delete/hits, recipe failure, `{{var}}` states, quick-cast file, JWT) | Mouse-only testers cannot type by definition; keyboard coverage exists. Not friction. |
| F-KA-19 (JSON shown as `Other · Decoded body`) | Renderer scope (render.md), not navigation. |
| F-KB-27, F-MB-21 (demo plugin `Hosts seen` stays at 0 rows) | Demo plugin data, not navigation; note to the plugin owner. |
| F-KB-12 (new finding title placeholder) | Covered inside UX-01-07 #6. |
| `lens-default-note` not producible from a fresh config | Test-harness precondition; add a harness flag. |

## 4. Spec conflicts to raise

1. **UX-01-06**: `shell.md` Part 3 / `toast.rs` — "a toast replaces the quick-action hints"; this roadmap keeps the three anchor hints. Reason: mouse reach (F-MA-11, F-MB-05, F-MC-09).
2. **UX-01-08**: `menu-layout.md` §7.2 / CLAUDE.md M9b — pivot section is "the context menu's first section"; moving it below the object's own actions (or reserving its height) is needed for stable aim (F-MA-05, F-MB-07, F-MC-11). Needs the user's pick between the two.
3. **UX-01-05**: `shell.md` Space menu composition is fixed by section; new rows must be added to the spec.
4. **UX-01-07 #1**: auto-selecting the newest Traffic row changes the first-frame state described in `shell.md` L-list; confirm.
5. New provisional chords (`shell.view_menu` `f7`/`alt+v`, `list.column_menu` `shift+f6`, `tutorial.back`/`tutorial.skip`, `message.view_next`/`prev`, `recast.tab_menu`, `apprentice.about`) go into `keybindings.md` §3.11 for the user's single layout pass. None reassigns an existing default.
