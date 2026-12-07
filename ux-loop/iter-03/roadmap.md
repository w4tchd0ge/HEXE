# UX roadmap, iteration 3

Inputs: the merged iter-03 keyboard and mouse reports (3 testers each, with
Regressions sections), iter-01/02 roadmaps and implementation logs,
`ux-loop/inventory.md`, CLAUDE.md, `docs/ux/{shell,keybindings,menu-layout,tour,interaction,intercept,settings,quick-cast}.md`,
and the source of `ui/status_bar.rs`, `toast.rs`, `app.rs` (start toast).
No code written. Default chords are the user's call: every new or changed
binding is named by action id, with a provisional chord only for
`keybindings.md` §3.11, and every item has a visible hint, menu row or clickable label.

## 1. Diagnosis

### 1.0 Checked, not changed (spec-conformant or settled)

- **Insertion dropdown "Checks for … ▸" submenu** (F-KC-19, keyboard B/C regression "+1 action"): by spec, `quick-cast.md` §(menu) item 3 says *one row* `Checks for <taxonomy> · N ▸`. Not a bug. Cost is a discovery one: see UX-03-09 (letter on the row).
- **`→` in Settings Sections enters the fields, and `→` on a field steps it and writes after 300 ms with `^Z undoes`** (F-KA-08): `settings.md` §186/§243 say exactly this. The slip is a focus-cue problem (`Tab` to Sections draws no change), not a stepping bug. Judged: not a data-loss bug (undoable, toasted). Fixed through the cue in UX-03-09, not by changing `→`.
- **`ctrl+t` off forwards held messages** (F-KA-07, F-MA-12): `intercept.md` §7 says "Turning it off forwards held messages, edited ones with their edits (as built)". Behaviour is spec-conformant; **but the same section's rule "never forward or drop a message the user cannot see" (Decision 1) is broken when Held is not on screen**. Real silent-action bug in how it reports itself; see UX-03-03 #4.
- **Held leave without a prompt** (F-KA-07 first half, F-MA-12): settled, listed in §3.
- **`Cast group?` / `Follow redirect?` / Apprentice Tier 2 start / single `[ Cast ]` scope confirm absent** (F-KC-06/-11/-14, F-MC-02/-07/-08): settled; listed in §3.
- Harness: `click` spacing, port collisions (kbA3 port 8080), `4xx` palette etc. are not re-reported as app bugs. F-MC-22-type "intermittent" Space › copy as (F-MA-22, once) is not reproduced; not planned.

### 1.1 Root causes

- **RC1 — Status-row hints are targets that change under the pointer.** The status row right-aligns whatever hints fit; a toast replaces tool hints, and when the toast text is long it also makes `Space menu` then `^P palette` give way (iter-02 deviation; `status_bar.rs` toast branch uses `fit_hints(anchor_hints, free − toast_w …)`), so `^G go to` slides right. When the toast ends, `^R recast` / `M-I ritual` / `F8 mode` occupy the cells where the toast link or `^G go to` was. The 5 s start toast (`TEMPORARY_HINT`) does the same at startup. A click aimed before the change but delivered after runs another action: **sent #20 to Recast** (F-MA-02), **sent #5 to Ritual** (F-MB3-05), opened the Space menu instead of Go to (F-MA-02, F-MB3-06), hid `F9`/`F8` for 5 s (F-MB3-18, F-MC-10). The code has no notion of "this target just appeared". **Real regression of UX-02-03.** Friction ids: F-MA-02, F-MB3-05, F-MB3-06, F-MB3-18, F-MC-10, F-MC-22, F-MC-27, F-KC-27.
- **RC2 — The peek lost its only mouse route at <100 columns.** `v peek` is a list hint ranked below the fixed cluster; at 80 it gives way (iter-02 deviation "anchors won"); the Space menu `views…` is the *source* menu; the row menu and the palette's near end have no peek row. Clicking a selected row does nothing. The tutorial's Traffic step ("then v peeks") is unreachable for a mouse user. **Real regression** (F-MA-01). Also `brief/raw/hex` have no key or menu (F-KA-11).
- **RC3 — Hints and toasts offer what the app then refuses.** Start toast `Save project as… keeps it` in the example project, where the action answers `unavailable in the example project` (F-KA-03, F-MA-08, `app.rs` `start_project` has no example case); `F9 points` in the Traffic list toasts `focus one` (F-MB3-04); Tags dialog `Esc close` hint not clickable (F-MA-13); `Go menu k Start the tutorial` vs toast `Ctrl+G k continues` while paused (F-KA-18); `Enter act` dropped at 80 (F-KA-24); `Temporary` hint for an example. One cause: hint text is static data, not tied to whether the action can run now.
- **RC4 — A click lands on the wrong object or action (hit-rect bugs).** The `◆ example :9000` crumb at 160 opens **Open project** (F-MA-03; rail project row action `ProjectOpen`, `shell/rail.rs:296`, vs crumb); header menu: right-click left of `Status` opens `Sort by URL` (F-MA-04, open since iter-01); Map peek: click on a row, `Enter open` opens the peek's own selected row (F-MB3-12); the folded-column crumb is gone at 120/80 (F-MA-03). Wrong-target class, so P0.
- **RC5 — iter-02 click-parity changes over-suppress.** "A first click that acted suppresses the second" and "a menu opened by a click is not closed by its second" now swallow legitimate clicks: Findings menu row clicked ~250 ms after opening only highlights (F-MB3-07); label click then double-click opens nothing (F-MB3-08); `›` first click only selects with no cue (F-MC-06); Settings label click only selects (F-MA-17, contradicts §6.1 "anywhere on its row"). **Real regression of UX-02-01.**
- **RC6 — Modes and state leak.** Skipping tutorial chapters leaves Insertion mode on (F-KA-15); a click on non-candidate text drops the mode silently (F-MC-11); mode stays after a check starts (F-KB-13); Ritual `ctrl+l` edits a Target field not drawn in the Payloads view (F-KC-08); a reopened Recast tab shows old attempts with an empty response (F-KC-12); exchange header blank after Esc (F-KA-14, F-MA-20); `▎` mark appears one click late (F-MC-05); stale toasts (F-KB-13, F-KC-27).
- **RC7 — Existing actions with no route, by key or by mouse.** Apprentice `about` (F-KC-01, F-MC-01, three iterations), Tier 3 panel no close (F-MC-03), Halt unreachable by Tab (F-KC-04), Oracle on (F-MB3-01, F-MC-21), Canary new (F-MB3-02), Rerun form dropdowns (F-MB3-10), Recast tab menu (F-KC-11), recipe share dialog (F-KC-23, F-MC-14), Group dialog hints/Delete (F-KC-13), Mark rows <150 columns (F-MC-09), HEXE's browser (F-MB3-03), tutorial buttons by keyboard (F-KA-01/02), bench menu (F-KC-24), `[ Start ]` example text.
- **RC8 — Focus is still unclear in several panes.** Settings pane focus (F-KA-08), CVSS rows (F-KB-11), Ritual `§` colour-only (F-KC-09, F-MC-18), canary/hits/issues selection colour-only (F-KB-12), platform tabs colour-only (F-MA-18), Settings Sections stray letters (F-MA-19), disabled rows grey only (F-KB-19). Carries UX-02-09, not started.
- **RC9 — Menu composition.** Missing titles/inconsistent (F-MA-05), editor/Space rows without letters (F-KA-19, F-KB-04, F-KC-20), Map node menu two blank rows (F-MB3-13, F-KB-10), Space band ends at col 101 and window frame shows through (F-MA-09, F-KC-03), Transmuter panel menu position (F-KC-21).
- **RC10 — 80x24 and narrow cuts.** Tutorial strip text cut (F-MA-11, F-KA-17), Findings choices (F-MB3-14, F-KB-16), stray `·` (F-MC-20), Cast Settings control loss at 72 and 79 (F-MC-19, F-KC-25), hex ASCII column (F-KA-10), Keymap status overlap (F-KA-09), Comparer `Modified` twice (F-MC-15).
- **RC11 — Classic names in lens copy.** `HTTP history`, `Logger`, `Site map`, `Proxy ›`, `Tools` (F-KA-12/13, F-MA-16, F-MB3-17, F-KC-10, F-MC-17), two different "Go to" menus (F-MB3-17).
- **RC12 — Text-input-only paths** (unchanged, documented): canary label, Recast target, `{{var}}`, JWT, quick-cast file, project name, Oracle URL, secrets. Mitigated where a dialog with buttons can be made (UX-03-08), otherwise `text-input-required`.

### 1.2 Real bugs versus friction

Real bugs (wrong action, silent action, or lost reach): RC1, RC2, RC4, the silent forward in RC3/#4, RC5, F-MA-13, F-MC-11, F-KC-08, F-KC-12, F-KA-15, F-MA-17. The rest is friction or polish.

### 1.3 Reported regressions, and which are real

| Report | Real? | Cause |
|---|---|---|
| Hints move under the pointer; click ran Ritual/Recast (F-MB3-05, F-MA-02) | **Yes**, from iter-02 UX-02-03 (toast links + give-way + start toast) | RC1 |
| Peek: no mouse path at 80x24 (F-MA-01) | **Yes**, iter-02 deviation (anchors won over `v peek`) | RC2 |
| Start toast offers Save as in the example | **Yes** (long-standing; now loud: F-KA-03, F-MA-08, F-MB3-18) | RC3 |
| Crumb gone at 120/80, wrong at 160 (F-MA-03) | Yes (wrong-target part); the folded crumb at 120/80 is by the give-way order (UX-02-04), not new | RC4 |
| Findings first-click only highlights; label click then double-click dead (F-MB3-07/08) | **Yes**, iter-02 UX-02-01 | RC5 |
| Insertion mode silently dropped by a click (F-MC-11) | Not new (tester says so) but a real bug | RC6 |
| Insertion dropdown checks in a submenu (+1 action) | **No** (spec, `quick-cast.md`) | 1.0 |
| Reopened Recast tab shows old attempts (F-KC-12); Ritual target in an undrawn view (F-KC-08) | Yes, new | RC6 |
| Palette notches 250 → 330 (F-MA-07), `lens-default-note` late/absent (F-MA-23) | Palette growth is real but follows rows added; fix in UX-03-08 #6 (Project block) and note in P2 | RC7 |
| Recast stacked at 72 loses `[ Cast Settings ]` (F-MC-19) | Yes, new narrow-width bug | RC10 (P2) |
| `r run` menu differs from Shift+F10 (F-KB-03) | Friction; by design (run submenu first) — P2 | RC9 |

## 2. Roadmap items

Priorities: P0 = wrong action or no reach; P1 = major friction; P2 = polish.

### P0

#### UX-03-01 · P0 · A status-row click runs the action that was drawn when the user aimed (RC1; carries UX-02-03)
- **problem**: see RC1. A toast appearing or expiring re-lays the hint row; a click then runs `^R recast`, `M-I ritual`, the Space menu or a toast link the user did not aim at. F-MA-02, F-MB3-05, F-MB3-06, F-MB3-18, F-MC-10, F-MC-22, F-KC-27.
- **change** (three parts, all required):
  1. **Settle rule (the safety net).** Every status-row `Button` target is keyed `(rect, action)`. `AppState` keeps, from the last drawn frames, the time each key first appeared in the status row (updated when the hit map is stored after `draw`, not inside `render`, so rule 4 holds). A press on a status-row button whose key has been drawn for **less than 600 ms** does nothing and shows no toast (a new key at the same cells counts as new). Anchor cells that never change are always live. Keyboard actions and every other row are unaffected.
  2. **Anchors keep their cells with a toast.** At ≥80 columns the cluster `^G go to · ^P palette · Space menu` is drawn at the same x with or without a toast; the toast is **ellipsized** to the room left of the full cluster (minimum 20 cells) rather than making `Space menu` and `^P palette` give way. If a link toast is cut, the link clause (`· <key> goes there/shows it`) is kept and the text before it is ellipsized. Below 64 columns keep iter-02's `^G go to` only. Replaces the iter-02 deviation "toast cut makes Space menu, then ^P palette give way".
  3. **Start toast does not hide hints.** Move `Temporary · …` and other startup notes out of the toast slot into a muted left-segment note that clears after 5 s and takes no hint cells (same mechanism as `AppState::progress`). Link toasts (`Created F-2 · Alt+Shift+F goes there`, `Sent to Recast #1`, `Sent to Ritual #1`, `Sent 24 B to Transmuter`, `Sent to Comparer #2`) get an `↗` after the text so that every clickable toast looks clickable; those that name no key still name the place in words (`goes to Ritual`).
- **consistency rule**: *A hint cell never changes its action in the half-second before it is clicked; a toast never moves an anchor.*
- **acceptance criteria**: (a) hit-map test at 80/100/120/160: the three anchor x positions are identical with no toast, a short toast, a 48-cell toast and the start note; (b) test: draw frame A with a toast link at rect R, replace the toast with the hint row, deliver a press in R 100 ms later: no action runs (record via the `Action` sink); 700 ms later it runs the hint; (c) harness: click `^G go to` 6 s after start at 80 and 120: opens the Go menu both times; click on the `Created F-2` link within its lifetime opens Findings; click on the same cell after it expired never sends to Recast/Ritual; (d) grep shows no toast text over 44 cells that has no ellipsis rule.
- **touches**: `ui/status_bar.rs` (toast branch, `fixed_cluster`, `draw_hint_row` targets), `toast.rs` (link marker), `app.rs` (`start_project`, `start_notice`, hit-map store, mouse press handler), `docs/ux/shell.md` Part 3 (revise the iter-02 give-way note).
- **risk**: **Spec conflict**: `shell.md` Part 3 / UX-01-06 "a toast keeps its whole text (≤48 cells)" now yields to the fixed cluster at <~100 columns (ellipsis with the link clause kept). Reasoning: a wrong action costs more than a cut toast, and the full text is in the toast's own action target. A 600 ms dead window delays a deliberate click on a just-appeared hint; accepted. Needs a time source the tests can fake (use the existing `Instant` injection used by `Toast`).

#### UX-03-02 · P0 · The peek has a mouse path and a visible name at every width (RC2)
- **problem**: At 80x24 there is no `v peek` hint, no row-menu row, no Space row, and a click on the selected row does nothing; the tutorial step needs it (F-MA-01). `brief/raw/hex` are palette-only (F-KA-11).
- **change**:
  1. **Row menu**: the Traffic and Logger row menus gain a row ` Peek` (`view.peek`, shows the live key, `Close peek` while open) in the first section after the pivots, at every width.
  2. **Space menu**: the Traffic tool block (the one that holds `views…`) gains `peek` (letter-less allowed) and, when a message view is open, `view: brief · raw · hex · render` rows (`message.view_*` actions that exist; no new chord).
  3. **Hint rank**: `peek` is a kept hint at <100 columns (rank above `^R recast`, `F8 mode`, `F9 points`; below only the anchors and `Enter open`) so it is on the row from the first selection at 80x24; it is clickable. Where it cannot fit, the row menu route in #1 is the guaranteed one.
  4. **A second click on the already-selected row at <100 columns** toggles the peek (Enter still opens the exchange; double-click still opens). One line in `interaction.md` §6.1.
- **consistency rule**: *Every keyboard-only toggle that a tutorial step names has a menu row and a hint, at the narrowest supported width.*
- **acceptance criteria**: mouse-only tester at 80x24 peeks in ≤2 clicks by 3 independent routes (row menu, second click, hint when it fits) and closes it in 1; tutorial step "Traffic: peek" completes by mouse at 80x24 and 120x40; keyboard unchanged (`v`).
- **touches**: `tools/peek.rs` (`LIST_HINTS`), `tools/proxy/lens_list.rs` (row menu), `shell/app_quick.rs` / `shell/lens.rs` (Space tool rows), `docs/ux/menu-layout.md`, `docs/ux/interaction.md` §6.1, `tutorial/data` (step anchor).
- **risk**: A fixed-composition row menu and Space block grow by one row; snapshot churn; none of the existing rows move except by one.

#### UX-03-03 · P0 · Hints and toasts say only what is true, and nothing is silent (RC3)
- **problem**: see RC3: start toast / `F9 points` / Tags `Esc close` / paused tutorial hint / silent forward by `ctrl+t`.
- **change**:
  1. **Example project**: `start_project` shows `Example project · changes are not kept` (muted note, UX-03-01 #3), never the `Save project as…` text; a temporary (not example) project keeps the old text. `Save project as…` in the palette/Space is shown disabled with the reason `not in the example project` instead of running and answering later.
  2. **`F9 points` (`shell.insertion_mode`) in the Traffic list**: with a row selected it opens that row's exchange and enters the mode (one action), instead of the `focus one` refusal; with no row it is not shown. In an opened exchange or Recast the hint is present (F-MB3-04), `Esc leave` names the way out.
  3. **Hint truth rule**: a hint appears only when its action is enabled in the current focus; add `ToolView`/`AppState` check `hint_enabled(action)` used by `status_bar::hints` (start with the ones reported: `F9 points`, `Enter act` kept at 80 in Mark rows, `Del cancel` on a finished scan task F-MB3-15, `Esc close` clickable in every dialog F-MA-13, Go menu row `k` reads `Continue the tutorial` while paused F-KA-18).
  4. **`ctrl+t` / `proxy.intercept_toggle` off with held requests**: the toast reads `Intercept off · 1 held request forwarded` (count, and `forwarded to the target`), and the toast is a link to the Traffic list showing it (`traffic row #N`). It does **not** change what is forwarded (spec §7 as built). Same toast when the proxy `Restart`/quit path forwards.
- **consistency rule**: *A hint is a promise: if the action cannot run now it is not drawn; an action that sends something names what it sent.*
- **acceptance criteria**: example-project start shows no `Save project as`; `app.project_save_as` row disabled there with a reason (test); `F9` from the Traffic list with a selected row enters the mode in 1 key/click; toast-text test for `ctrl+t` with 1 and 3 held; grep test: no hint in `hints()` whose action `apply` answers with a refusal toast for the reported 5.
- **touches**: `app.rs`, `engine/example.rs`, `ui/status_bar.rs`, `tools/proxy/{mod,intercept}.rs`, `tools/insertion.rs`, `shell/app_quick.rs`, `dialog.rs`, `tutorial/*`.
- **risk**: **Spec tension for the user** (not changed here): `intercept.md` §7 (forward on off) versus Decision 1 (never forward what the user cannot see). Alternative if the user prefers: keep the held items held when `ctrl+t` is pressed outside Held. Recorded in §3 open items.

#### UX-03-04 · P0 · Hit rectangles match what is drawn in them (RC4)
- **problem**: crumb `◆ example :9000` at 160 opens Open project; right-click left of `Status` opens `Sort by URL` (open since iter-01); a click on a Map peek row then `Enter` opens another row; at 120/80 the Host crumb has no hit (F-MA-03, F-MA-04, F-MB3-12, F-MA-20).
- **change**:
  1. A generic **hit-map audit test** over the headless app at 80x24, 120x40, 160x45 for Traffic, Held, Map, Findings, Signals, Jobs, Recast: for every recorded `Button`/`Header`/`Crumb` rect, the action must be the one the text in the rect names (lookup by a test table `text → action id`); rects of different actions must not overlap; the context line crumb rects exclude the rail.
  2. Fix what the audit finds, at least: crumb rect and action (crumb opens the column menu of the folded column; the project row in the rail keeps `ProjectOpen`); right-click header cell maps to the **column under the pointer** (rect = drawn label width plus its padding; verified with a property test over every x of the header at 80 and 120); a click on a peek row selects it, so `Enter` opens that row (not the first).
  3. After `‹ back` the context line's right segment `#N · source · time` is redrawn from the kept record (iter-02 UX-02-10 #1 is claimed done; add the frame test the tester shows missing).
- **consistency rule**: *The rectangle of every clickable thing is exactly its drawn text, and the action is what the text says.*
- **acceptance criteria**: audit test green; the three F-ids reproduce no wrong action in the harness; the crumb is visible and works at 120/80 via the view menu route of UX-03-01's anchors (or is reported by the audit as folded, with its menu reachable from `proxy ▾`).
- **touches**: `shell/context_line.rs` (`Step::Crumb`), `shell/rail.rs`, `tools/proxy/{render,table,columns}.rs`, `tools/target/{surface_render,mod}.rs`, `testkit/`.
- **risk**: Audit may report more mismatches than the three; each is a bug, size accordingly. Folded crumb at <150 stays hidden by the L7 give-way order.

### P1

#### UX-03-05 · P1 · A click always does its job, once (RC5; carries UX-02-01)
- **problem**: see RC5. F-MB3-07, F-MB3-08, F-MC-06, F-MA-17, F-MB3-09.
- **change**:
  1. A menu **row** always runs on click. The "opened by the first click of a double click" guard applies only to a release at the **same cell as the click that opened the menu** within the double-click window.
  2. A **double-click on a label** always acts (opens the Findings Status/CVSS menu), whether or not the first click selected it; the status hint `Enter menu` / `Enter metrics` stays.
  3. A `‹ value ›` form row: first click on `›` or `‹` steps (never only selects), the row shows `▸` and `‹ ›` in `text`; keyboard `←/→` unchanged (Ritual, Transmuter).
  4. Settings: a click on a box row's label or box flips it on first click (as `interaction.md` §6.1 says); in Tutorial › Help, the `•` and the word both select the choice.
  5. `New finding` title edit: Status/Severity value clicks cancel the edit visibly (`Not saved`) and act; a click elsewhere commits or cancels visibly (carries UX-02-09 #6).
- **consistency rule**: *One click does what the key does; a second click does not undo the first.*
- **acceptance criteria**: click on any Findings menu row within 100 ms of open runs it (property test over every row); click then double-click on `Status` opens the menu; `›` first click steps in Ritual Type and Transmuter; Settings label click flips the box.
- **touches**: `menu.rs`, `app.rs` (double-click suppression), `tools/findings/*`, `tools/ritual/*`, `tools/settings/*`, `docs/ux/interaction.md` §6.1.
- **risk**: The guard can only be narrowed, not removed: keep a test that a double-click on a menu opener still does not close it.

#### UX-03-06 · P1 · Modes and views end where the work starts and never show stale state (RC6; carries UX-02-10)
- **problem**: F-KA-15, F-MC-11, F-KB-13, F-KC-08, F-KC-12, F-KA-14, F-MA-20, F-MC-05, F-KB-13, F-KC-27.
- **change**:
  1. Tutorial skip, chapter change, `tutorial.skip` and Esc **end any mode** (Insertion, Mark rows, Resize) the tutorial opened; the status line never shows `INSERTION …` outside the mode.
  2. A click on non-candidate request text in Insertion mode keeps the mode and toasts `Not an insertion point · Esc leaves`; Enter on a check ends the mode (status line shows `Scanning…`).
  3. Ritual `ritual.edit_target` (`ctrl+l`) is available only in the view that draws the Target; elsewhere it switches to Positions and focuses it (so it is never an invisible field).
  4. A reopened Recast tab shows `No attempts yet` or the stored response; never an attempts strip over an empty response pane.
  5. `close_exchange` keeps the preview record so the right column header never goes blank; the `▎` change mark and any gutter state are computed in the same frame as the edit; a toast is cleared when the event it describes ends (`Sent to Recast #1` clears on the next cast, `Created F-2` on leaving Findings).
  6. Add the iter-02 UX-02-10 #6 invariant test helper (frame after action equals frame after one more redraw) for these surfaces.
- **consistency rule**: *The screen is a pure function of state at the end of an action.*
- **acceptance criteria**: a frame test per F-id; the headless tutorial test asserts `mode == None` after every chapter skip.
- **touches**: `tutorial/app_*`, `tools/insertion.rs`, `tools/ritual/*`, `tools/recast/*`, `tools/proxy/mod.rs`, `toast.rs`.
- **risk**: Low; ritual target rule changes `ritual.edit_target`'s no-op in Payloads to a view switch.

#### UX-03-07 · P1 · The tutorial can be driven by keyboard and mouse at every width (RC7, RC10; carries UX-02-05)
- **problem**: callout buttons show no key; map `[ Start over ]`/`[ Close ]` unreachable; `example-restart-confirm` unreached by both; Press steps for Space/palette complete only after Esc and say nothing; strip cut at 80x24; paused tutorial text not a link (F-KA-01, F-KA-02, F-MA-11, F-MA-14, F-MA-15, F-KA-18, F-KA-17).
- **change** (as iter-02 UX-02-05, unchanged scope, re-prioritised because the peek step now has a route):
  1. A ` Tutorial ` quick menu (L19-L21 pattern, own `[tutorial_menu]` context, every row an `Action`: next, back, skip, show me, map, end), opened by the Go row `k` while running and by a clickable `menu` hint drawn in the callout. Shows live keys if bound; **no chord chosen**.
  2. The map: Tab/arrows reach `[ Start over ]`/`[ Close ]`, drawn bold+underlined; both open the existing confirms (`example-restart-confirm` becomes reachable). `Open example project` in the palette from the example project opens that same restart confirm rather than answering `This is the example project`.
  3. 80x24: callout form or one-line form, never cut by `…` (extend the headless test over every step at 80x24); chapter and `leads found N of 3` in the title.
  4. Press steps for `shell.space_menu`/`app.palette`/`app.help` complete when the action runs, per `tour.md` §6.2.
  5. `Tutorial paused · {tutorial.continue} continues` is a link.
- **consistency rule**: *The tutorial is never harder to drive than the tool it teaches.*
- **acceptance criteria**: keyboard-only tester reaches the last card in ≤12 actions via the menu; `[ Start over ]` by Tab; every step's words uncut at 80x24; Space-menu Press step completes on open; the tutorial test passes.
- **touches**: `tutorial/*`, `ui/tutorial.rs`, `shell/quick_menu.rs`, `assets/keymap.default.toml` (`[tutorial_menu]` context, no chords), `docs/ux/tour.md`, `docs/ux/keybindings.md` §3.11 (context only).
- **risk**: Tutorial checklist rows: Main tutorial `none`; Last card `tutorial.menu`. Tour data change needs the headless run green.

#### UX-03-08 · P1 · Existing actions get a route by key and by mouse (RC7; carries UX-02-08, UX-02-11)
- **problem**: see RC7. Item list ordered by reach cost.
- **change** (all by action id; provisional chords only where stated):
  1. **Apprentice `about`**: `apprentice.about_menu` opens a quick menu from a click on the line, by Tab to the line + Enter, a Space row `about…` and the palette (today the row runs and nothing opens, third iteration). `[ Halt ]` reachable by Tab in the window and its key shown in the status line while running; the Tier 3 panel gets `[ Close ]`, closes on outside click, opens on `Run` and shows tab keys.
  2. **Oracle off**: the Signals empty text `Turn it on in Settings › Oracle` and the toast `Oracle is off · …` are links (`app.show_settings` at Oracle); Settings › Oracle values are click targets (backend choice, same as `Enter values`).
  3. **Canary new/rename**: framed dialog `┏ New canary` with a text field, `[ Create ]` `[ Cancel ]`, `Enter`/`Esc` shown; a click outside cancels visibly.
  4. **Rerun scan form**: `Check ▾`, `Point ▾`, `Recipe ▾` open their pickers on click and Enter (they are fields of the form, not labels).
  5. **Recast tab menu** (`recast.tab_menu`: rename, duplicate, close, close others, Group…, Reopen): palette row, Space row `tab…`, right-click on the context-line item. **Provisional chord `shift+f4`** (unbound per grep of `keymap.default.toml`; not checked against §3.11).
  6. **Recipe share**: `Share…` opens `┏ Share <name>` with the string selectable and `[ Copy ]`; the toast alone is no longer the whole result. Group dialog shows its own hints (`Tab next · Enter apply · Esc cancel`) and `[ Delete group ]` by letter `d`.
  7. **Mark rows below 150 columns**: starting the mode shows `Mark rows · Rail needs 150 columns` and marks the Recast tab strip instead of nothing (clicks on tabs mark them).
  8. **Project actions**: `Open project…`, `New project…` (clickable), `Save project as…`, `Recent` in a Space-menu `projects…` block (iter-02 UX-02-06 #3, not built); this removes the 330 wheel notches.
  9. **HEXE's browser**: a Space row `browser…` and a Jobs chip, opening the confirm or `cannot start` with the reason.
- **consistency rule**: *Every action in the palette has a visible key or menu row; every clickable word has a palette row.*
- **acceptance criteria**: `apprentice.about_menu` in ≤3 keys / 1 click; canary created by mouse with `[ Create ]`; Rerun with changes changes Check by mouse; `Open project` ≤3 clicks without the palette; Recast tab menu ≤3 keys; browser confirm reached (inventory `browser-*` unreached no more).
- **touches**: `tools/apprentice/*`, `apprentice/*`, `tools/oracle/*`, `tools/canary/*`, `tools/scanner/form*`, `tools/recast/*`, `tools/transmuter/recipe/*`, `shell/app_quick.rs`, `project_picker.rs`, `tools/jobs/*`, `docs/ux/keybindings.md` §3.11.
- **risk**: Large; if time is short, do #1, #3, #4, #8 first (they unblock inventory ids). Space menu is fixed-composition: update `shell.md`.

#### UX-03-09 · P1 · One focus cue per pane; Settings never changes by a slip (RC8; carries UX-02-09)
- **problem**: F-KA-08 (Tab to Sections shows nothing, then `→ →` saved a value), F-KB-11, F-KB-12, F-KC-09, F-MC-18, F-MA-18, F-MA-19, F-KB-19, F-KB-05.
- **change**:
  1. **Settings**: the focused pane draws its rule `━ ▸ Title ━` and the other `─`; the cursor row in an unfocused pane keeps only a muted `▸`; entering fields with `→` from Sections lands on the first row **without stepping**; the status line names the focus (`Settings › Fields` / `Sections`). A saved step toast says what changed: `Duplicate similarity 0.80 → 0.85 · ^Z undoes`.
  2. `▸` on the cursor row of the canary list/Hits, Scan Issues, Map card rows, Findings Detail, CVSS metric rows, bench items.
  3. Ritual template positions: reversed/underlined span and `§` markers (display only) in `none`/16-colour; platform tabs and Scry sides get `●`/`○`; disabled menu rows are `text_disabled` with `·` and the reason.
  4. Settings Sections: the letters are on all rows or on none.
- **consistency rule**: *Exactly one focus cue per pane; state is never colour alone.*
- **acceptance criteria**: screen test per pane (one focused rule, one `▸`); a test that `Tab`,`down×5`,`right`,`right` from the Settings fields changes at most the value that is named in the toast; `none`-mode capture shows `§`.
- **touches**: `tools/settings/*`, `tools/canary`, `tools/scanner`, `tools/target/card*`, `tools/findings`, `tools/ritual/render.rs`, `ui/overlay.rs`, `docs/ux/theme.md` §5.
- **risk**: Snapshot churn in 16/none modes; `§` is display only (rule 2).

### P2 (not in this pass's must-ship set)

- **UX-03-10 · P2** Lens copy pass (carries UX-02-11 #5, UX-02-14): `HTTP history`/`Logger`/`Site map`/`Proxy ›`/`Tools` in lens text (F-KA-12/13, F-MA-16, F-MB3-17, F-KC-10, F-MC-17); `[ Show in Map ]`; one `Go to` menu (lens chip and `^G` agree, F-MB3-17); `bodies:` placeholder; sockets context line `proxy ▾` consistent; Dashboard row in Go.
- **UX-03-11 · P2** Menu composition (carries UX-02-07): titles for header/Held/column/pivot menus (F-MA-05), Map node menu blank rows (F-MB3-13), letters on editor/Space rows (F-KA-19, F-KB-04, F-KC-20), Space band full width and window-border show-through (F-MA-09, F-KC-03), Transmuter panel menu anchoring (F-KC-21), `r run` equals Shift+F10 cursor (F-KB-03), bench menu by keyboard (F-KC-24), Map `M-V views` and `/ filter…` at 120 (F-KB-01/02).
- **UX-03-12 · P2** 80x24/72/79 layout (carries UX-02-12): Findings choices wrap not cut (F-MB3-14), Settings Project/Files and Keymap status overlap (F-KA-09, F-KA-17), stray `·` in status (F-MC-20), stacked Recast with Cast Settings keeps `[ Cast Settings ]` at 72 and 79 (F-MC-19, F-KC-25), hex view ASCII column (F-KA-10), Comparer `Modified` twice (F-MC-15), Tier 3 panel opens on first tab (F-KC-05), cookie reveal named by key (F-KB-07).
- **UX-03-13 · P2** Empty states that teach: Scope with 0 rules (F-KB-06), `Hosts seen` empty (F-MB3-16/F-KB-18), Map empty filter, `recast-in-flight` visible (0 ms casts: a 300 ms minimum `Sending…`), undefined `{{foo}}` warns before sending (F-KC-26, settled? no: it sends; the warning is a P2 note, not a confirm).

## 3. Out of scope / deferred

| Item | Why |
|---|---|
| `Cast group?` / `Follow redirect?` confirm absent (F-KC-11, F-KC-14, F-MC-07, F-MC-08) | **Open for the user** (settled in spec: confirm only for out-of-scope/risky). Testers saw both cast at once; an out-of-scope member does show `Cast group?`. |
| Held leave without prompt (F-KA-07, F-MA-12) | **Open for the user.** Testers saw `Go to Traffic` with 1 pending leaving it pending, status `Intercept on · 1 pending` keeps showing. Not changed. |
| Apprentice Tier 2 start has no confirm (F-KC-06, F-MC-02) | **Open for the user.** The palette row starts `Listening … Tier 2 scope-caged send` at once; window rule names Tier 2. |
| Single `[ Cast ]` without scope confirm (F-KC-26-adjacent, design note §11.1) | **Open for the user.** `Recast [ Cast ]` with an out-of-scope target sends; testers noted none. |
| `ctrl+t` forwards held on turning off | Behaviour per `intercept.md` §7, kept; only reporting changed (UX-03-03 #4). **Open for the user:** keep held instead. |
| Insertion dropdown checks under `Checks for … ▸` | Spec (`quick-cast.md`). A letter on that row is in UX-03-11. |
| Text-only paths (canary label, project name, Oracle URL, JWT, `{{var}}`, secrets, quick-cast file, Recast target) | `text-input-required` by nature; UX-03-08 makes dialogs with buttons where a framed form is cheap. |
| `recast-in-flight`, `scans-cancel-confirm`, `settings-api-key-remove` (no keychain), `plugin-row-menu` (needs proxied request to the demo's real port), `render-states` (needs `html.chromium`), `settings-problems` | Environment/timing, not UI; need test setups (slow demo endpoint, `HEXE_KEYCHAIN`, a build with the Chromium feature). F-KA-22 (saved `html.chromium` never offered, no `unavailable` line) is a real P2 copy bug under UX-03-12. |
| Keybinding defaults | The user's pass: only `recast.tab_menu` `shift+f4` is proposed (UX-03-08 #5); nothing else needs a chord. |
| Classic-shell fixes | Classic stays as is. |

## 4. Loop status after iter-03

Surfaces from `inventory.md` still unreached after iter-03 (tester counts: keyboard A 92 of 98 yes, B/C 68 of 95; mouse A 84 of 98, B 49 of 82, C 63 of 95).

| Surface (inventory id) | Keyboard | Mouse | Addressed by this roadmap |
|---|---|---|---|
| held-leave-confirm | unreached | unreached | no: settled, open for the user |
| render-states | unreached | n/a | no: needs a Chromium build; copy gap in UX-03-12 |
| example-restart-confirm | unreached | unreached | **yes**: UX-03-07 #2 |
| project-save-as / project-picker-new / project-switch-confirm | partial | partial/no | **yes**: UX-03-03 #1, UX-03-08 #8 (name entry stays `text-input-required`) |
| apprentice-about-menu | unreached | unreached | **yes**: UX-03-08 #1 |
| apprentice-tier2-confirm | unreached | unreached | no: open for the user |
| tier3-run-panel / tier3-approvals | partial | partial | **yes**: UX-03-08 #1 (close, tab keys) |
| recast-tab-menu | unreached | n/a | **yes**: UX-03-08 #5 |
| recast-bench-menu | unreached (rail) | covered by rail | partial: UX-03-11 |
| recast-cast-group-confirm / recast-follow-redirect | partial | no | no: open for the user |
| recast-template-picker | yes (kb) | unreached | no: Map service Run ▸ has no Recast row; add a row in UX-03-11 (carry) |
| recast-in-flight / recast-error / recast-withheld-vars / recast-hook-note | no | no | no: need slow/failing demo or typed text; P2 note |
| recipe-share | unreached | unreached | **yes**: UX-03-08 #6 |
| recipe-hmac-key / recipe-failed / transmuter-jwt | partial | no | no: typed text |
| canary-new / rename / delete / hit-detail | partial | no | **yes**: UX-03-08 #3 (mouse path) |
| browser-confirm / strip / refused / reset | unreached | unreached | **yes**: UX-03-08 #9 |
| scans-cancel-confirm | unreached | unreached | no: timing; Rerun form fixed in UX-03-08 #4 |
| oracle-consent / Oracle on | unreached | unreached | **yes**: UX-03-08 #2 (consent shows once the backend is chosen; server URL is typed) |
| plugin-row-menu | reached (kb) | unreached | no: needs real proxied traffic; `Hosts seen` empty state in UX-03-13 |
| map-surface-empty | partial | unreached | no: typed filter; P2 |
| ritual-out-of-scope | reached | unreached | no: toast cut `…` and misnamed confirm in UX-03-10 |
| tutorial-not-yet / tutorial-last | partial | no | **yes**: UX-03-07 |
| traffic-peek (80x24, mouse) | yes | **lost** | **yes**: UX-03-02 |
| settings-api-key-remove / settings-secret (mouse) | n/a | no | no: keychain and typed text |
| findings-duplicates-menu | partial | partial | no: UX-03-11 (Merge picks) |
