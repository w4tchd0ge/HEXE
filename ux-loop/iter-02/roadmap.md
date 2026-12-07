# UX roadmap, iteration 2

Inputs: `nav-report-keyboard.md` (kbA2/B2/C2: 23+22+27 friction entries), `nav-report-mouse.md` (msA2/B2/C2: 22+19+20), `iter-01/roadmap.md` and `iter-01/implementation-log.md`, `inventory.md`, the specs named in the brief. Source read for diagnosis: `tools/ritual/mod.rs`, `tools/transmuter/recipe/mod.rs`, `tools/recast/settings.rs`, `engine/apprentice_driver.rs`, `ui/status_bar.rs`, `shell/context_line.rs`, `tools/proxy/mod.rs`, `docs/ux/{recast,tour,intercept,apprentice,keybindings}.md`.

Conventions (unchanged from iter 1):
- Keys are named by **action id**. A chord marked *provisional* goes on the `docs/ux/keybindings.md` §3.11 table with its conflicts; the user settles the layout in one pass. **No existing default is reassigned.** Items below add no new chord except where marked.
- Every item that adds or changes an interactive feature ends by updating the feature's `docs/ux/<feature>.md` **Tutorial checklist** and the tutorial data (`tour.md`, tutorial test green). Not repeated per item unless something specific is needed.
- P0 = a surface or action cannot be reached, data is lost or wrong, or iter-01 broke it; P1 = major friction; P2 = polish.

---

## 1. Diagnosis

### 1.0 Harness artefacts and spec-conformant behaviour (checked, not changed)

| Report entry | Verdict | Evidence |
|---|---|---|
| "Ritual Type selector and Transmuter add-operation now need a double-click" (F-MC-07, F-MC-20) | **Not a regression; a real single-click gap that iter-01's accidental double-click masked.** | `tools/ritual/mod.rs` ~2093: `Click` only sets `s.selected`; `activate(...)` runs only for `DoubleClick`. `tools/transmuter/recipe/mod.rs:3272` `click(.., double)`: catalog rows add only `if double`. The footer says `Enter add`, giving a mouse user no hint. Fixed in UX-02-01. |
| Tier 2 "port in use / Cannot bind" (F-KC-02/06 text, F-MC-03 start) | **Environment.** Shared 8072 across testers. |
| `Start the Apprentice at Tier 2?` confirm expected (F-KC-06, F-MC-03) | **Open question for the user; none added.** `apprentice.md` specifies confirms for pending sends/checks, not for starting a tier. |
| `Cast group?` confirm expected (F-KC-11, F-MC-08) | **Follows spec.** `recast.md` §B.6.2: the confirm appears only when a member is out of scope (all-in-scope groups start at once). Testers' groups were in scope. |
| `Follow redirect?` confirm expected (F-KC-11, F-MC-09) | **Follows spec.** `recast.md` §C.10: the confirm appears only for a risky hop (link-local/metadata, another host, loopback/private resolution); a same-host hop is followed. The demo redirect was same-host. |
| Single `[ Cast ]` has no scope check | Still **owed**, `recast.md` B.6.2 and design note §11.1 ("a separate small item"). Not in this pass; flagged to the user (section 3). |
| Leaving Held with 1 pending gives no prompt (F-KA-07, F-MA-12) | **Follows spec.** `intercept.md`: pending items stay in the queue, `N pending` is a clickable target; nothing leaves until the user acts. Only the Apprentice window denies on leaving. |
| `terminal-choice` shows `(best guess)` not `(detected)` (F-MA-22, kbA) | Under the harness `TERM=xterm-256color` detection has nothing to tell. Not a defect; re-check on a real terminal. |
| Live tip reads `Press palette › Pivot (next actions)` (F-KA-03) | **Spec fallback** (`tour.md` tips: no key bound, so the line names `{app.palette} ›` + the row). It reads oddly because the user has not chosen the keymap yet; resolves in the user's keymap pass. "Cast Settings decodes them" is the feature's real name. Not changed. |
| Tour/tip cards have no key for `[ Don't show again ]` (F-KA-23) | **Spec**: tips/tours are never modal and take no key; `tip.dismiss_forever` is bound only in `[tip]` and its default is the user's call (`keybindings.md` §3.11, C49). Not changed. |
| Demo target port differs per launch (F-KA-21) | Harness. |
| Static `Recording the example session…` hiding hints | Partly real; see UX-02-03. |

### 1.1 Root causes

**RC1 · Row click selects; the value, choice or add action needs a double click.** No project-wide rule says what a click on a value row does, so each pane picked its own. Ritual form choice rows, Transmuter Operations catalog, Findings Detail values (click on `Confirmed` does nothing; only the label selects; menu then opens 7 rows below), Settings checkbox label, Map param/URL card rows and 80x24 peek rows, Oracle backend choices, CVSS row, canary prompt. F-MC-07, F-MC-20, F-MB2-01, F-MB2-02, F-MB2-04, F-MA-08, F-KB-06, F-MB2-06. Carries UX-01-10 #1/#2/#6 and UX-01-16.

**RC2 · Wrong or lost data after an action (real bugs).**
- F-KC-09: Cast Settings `e` refused ("Nothing to decode"), focus silently moves to the Request editor with the selection kept, the next letter (`t`) **replaces the selected bytes**. `tools/recast/settings.rs` `selection_layers` toggles `settings.open` before it can refuse.
- F-KC-14/15: Ritual header `6 requests`, `f4` produces `12 results` (every other row an empty payload); after declining out-of-scope the progress says `0/0 · idle` over old rows.
- F-KA-08: Settings › Apprentice saves the endpoint, then the key entry answers `✗ API key not saved · no model endpoint is configured`; the row then says `Use API key is off` while the box says `[x] on`. `engine/apprentice_driver.rs` ~2360 `set_api_key` reads `driver().lock().config.account()`, a config that is not refreshed by the Settings write.
- F-KA-11: Oracle token: after `enter text enter` the secret is drawn in clear until `v`; row says `v hide`, status says `v show`.
- F-KC-12: after Follow redirect the Recast context line still reads `1 POST /login` while the request is `GET /account`.
- F-KB-04/F-MB2-14: after the last scope rule is removed, Map still says `in scope 1` / `host · in scope`.

**RC3 · State that only repaints after the next input.** `‹ back` leaves the exchange column without its `#id · source · time` header (F-KA-19, F-MA-20: `pop_top` → `close_exchange` clears the preview record, `exchange_line` needs `previewing()`); the Scope view's first draw has no `Include (n)` heading (F-KB-03, F-MB2-11, unchanged since iter 1); the `▎` change mark appears after the next click (F-MC-06); INSERTION mode stays on after a check starts (F-KB-14, F-MB2-15); scan task menu offers `Cancel scan · not running` and `Del cancel` on a finished task (F-MB2-17).

**RC4 · The status-line hint cluster has no fixed position, and anchors are not stable.** UX-01-06 pinned the anchors only while a toast shows. Otherwise hint x depends on the variable left text (`A set · ^F12 compare`, `Recording the example session…`, `‹ back`), and `Loading plugins…`, `Recording…`, toasts and stale toasts (`Scanning…`, the credentials error) still hide hints for seconds. A habitual click on the old `^P palette` cell hit `Sh-F9 halt` in the Apprentice window and **halted the Apprentice** (F-MC-02). F-MA-02, F-MA-13, F-MA-21, F-MB2-05, F-MB2-10, F-KB-15, F-KA-06, F-KC-04, F-MC-11 (`F8 mode` missing at 80 cols).

**RC5 · Iter-01 itself shrank the context line.** The `▾` marks (UX-01-01) took cells and the give-way drops chips earlier (implementation log, "give-way drops a chip or a gap earlier"). In the example at 120 (the default size) the list column is ~62 cells and the folded crumb `127.0.0.1:9002` plus `/ filter…` leave no room for `2xx…5xx static scope`, though they fit at 80 and 160. The tutorial step "Or click 5xx" has no target (F-MA-01). And an active quick filter is invisible: `4 of 20 flows` with no chip and no `clear` (F-KA-05, same in iter 1). Real regression.

**RC6 · Keyboard parity gaps for widgets that only the mouse drives (carries UX-01-09).** Tutorial `[ Show me ] [ Next ] [ Back ] [ Skip ]` have no key and the last card took 26 palette actions (F-KA-01); the tutorial map's `[ Start over ]`/`[ Close ]` cannot be focused (F-KA-02); `apprentice` `about` line does nothing by key, palette row or click (F-KC-01, F-MC-01); `Alt+V` in an opened message opens Traffic views, not brief/raw/hex (F-KA-12); Recast tab menu (rename/duplicate/close others) has no path (F-KC-11 `recast-tab-menu`); Space menu tool rows have no letters and left/right stay in the Go column, about 18 Tabs (F-KC-20, F-KB-02); the rail cursor switches lens at once so the bench menu is unreachable (F-KC-24); menu letter jump does not reach `Convert selection` (F-KA-15).

**RC7 · Mouse parity gaps for widgets only the keyboard drives (carries UX-01-10).** Oracle cannot be turned on by mouse (F-MB2-04); `New canary label:` is a bare prompt that any click drops (F-MB2-06); Tier 3 panel has no close button, outside click does nothing (F-MC-04); HEXE's browser has no entry in Space/palette/Settings/Jobs (F-MB2-07); `+ Run a tool` in the example project only toasts (F-MB2-08); `[ Start ]` Apprentice in the example is offered then fails with `[ Retry ]` that repeats it (F-KC-02); toasts that name where to go are not links (F-MB2-09); Open/Save project and `New project…` are palette-only at the bottom of about 260 rows, about 250 wheel notches (F-MA-05, F-MA-06, F-MB2-19, F-MA project-picker-open); Mark rows with nothing markable closes silently (F-MC-10).

**RC8 · Menus are the wrong shape.** The Findings list menu begins with `No pivots here` and five to seven blank rows (UX-01-08 reserved 7 pivot rows for every menu, even kinds that have no pivots) pushing Export/Import behind `▾ 6 more`, and the wheel does not scroll a menu (F-KB-10, F-MB2-13). Titles still say `request #21` for a scan task, `request #6` for a Comparer response item, `request #20` for Comparer items (F-KB-13, F-MC-17, F-MA-04 column menu untitled). Findings status menu draws 7 rows from its row (F-KB-06, F-MB2-02). Transmuter panel menu from the keyboard draws at row 4 (F-KC-23). `Convert selection` takes 9-15 arrows (F-KA-15). Right-click on the left half of the `Status` header opens `Sort by URL` (F-MA-03, overlapped hit rect).

**RC9 · Colour is still the only cue in some places.** Canary rows, Hits rows and scan Issues rows (selected = grey bg only, F-KB-12); Ritual template positions (dark-red bg, no `§`, F-KC-16/F-MC-19); Ritual confirm buttons (F-KC-13); walkthrough platform tabs and Scry `Side by side/Unified` (F-MA-09); disabled menu rows (F-KB-22); new-finding title edit has no visible frame and swallows clicks (F-KB-07, F-MB2-03); Findings `Alt+Shift+F` lands in list or detail (F-KB-08); after first run `j` did nothing and nothing showed which pane had focus (F-KA-22). Carries UX-01-07 #2-#9.

**RC10 · Classic names and mismatched copy in lens screens (carries UX-01-12 #3/#4).** `HTTP history`, `Logger`, `Site map`, `Proxy ›` in copy (F-KA-14, F-KB-17, F-KC-26, F-MA-16); proxy address differs (Traffic `:9000`, Held `:46863`, dialogs `:8080`, F-KC-08, F-MA-17, F-MA-18); Forget dialog names Enter twice (F-KA-20); `v show`/`v hide` mismatch; New Cast vs Quick Cast forms disagree on Enter/Tab and the status line still reads `Insertion mode` under them (F-KC-17); Dashboard has a lens chip and no Go-to row (F-KB-16); plugin tab chip lacks `▾` (F-MB2-18).

**RC11 · Palette ranking and reach.** `4xx` ranks `Ritual: Toggle results filter: 4xx` before Traffic's, and Enter leaves the lens without a word (F-KA-04); `ctrl+p text:note` ranks `Oracle: Edit payload note` first; no position indicator, no category jump (F-MB2-19, F-MA-06).

**RC12 · Small-screen layout (80x24 and narrower).** Tutorial is a **one-line strip with the step text cut** and no chapter or leads counter at 80x24 (F-KA-18, F-MA-11): `tour.md` says the one-line form is for a free row and the three-row strip "only when no row is free", and iter-01 fitted the full callout; a deviation. Also Settings Project/Files cut, Keymap status overlap (F-KA-09), Findings choices cut with no `…` (F-KB-19, F-MB2-12), stray `▀` in the Map peek (F-KB-18), param card rule gap and stray `creds –` (F-KB-20), Cast Settings dropped at 79 and `auto length` at 80 (F-KC-25), Space band ends at col 101 (F-MA-07), quit dialog cut (F-MA-18), Comparer toolbar `Modified` twice (F-MC-16).

### 1.2 Real bugs versus navigation friction

**Real bugs (fix first):** RC2 (all six), RC3 (all), the Apprentice halt-by-misclick part of RC4, RC5 (chips gone at the default size), the Recast 80x24 tutorial strip in RC12, F-MB2-02 and F-MB2-03 under RC1/RC9 (Findings value click dead, title edit swallows clicks).
**Navigation friction:** RC1 (the rest), RC4 (the rest), RC6-RC11, the other layout items.

### 1.3 Regressions reported by testers, and which are real

| Reported | Real? | Cause / note |
|---|---|---|
| kbA: traffic-chip-filters worse, `4xx` first match leaves Traffic (F-KA-04) | **Real** | New palette entries (Ritual filter chip rows) rank above; UX-02-06 |
| mouse A: traffic-chip-filters not shown in the example at 120 (F-MA-01) | **Real** | iter-01 `▾` widths + give-way (RC5); UX-02-04 |
| mouse A: tutorial-callout at 80x24 became a cut strip (F-MA-11, F-KA-18) | **Real** | Deviates from `tour.md`; UX-02-05 |
| mouse A: project-picker-open 25 to 250 notches | **Real friction, not a code regression**: the palette grew; only palette access. UX-02-06 |
| kbC: Apprentice window hints lost `z open` (F-KC-04) | **Real** | First-open status line is taken by the startup toast; UX-02-03 |
| kbC: Cast Settings `e` moves focus, next letter overwrites (F-KC-09) | **Real, new data loss** | UX-02-02 |
| kbC: Ritual `6 requests` → `12 results` (F-KC-14) | **Real bug** (not previously exercised) | UX-02-02 |
| kbC: Recast context line stale after Follow redirect (F-KC-12) | **Real** | UX-02-02 |
| kbC: Tier 3 panel opens on `Plan` (F-KC-05) | **Unverified**; may be intended (Plan first); P2 check against `apprentice.md` | UX-02-13 |
| mouse C: ritual-payloads and recipe-add-operation "worse" | **Not regressions**; single click never worked, iter-01 masked it | UX-02-01 |
| mouse C: halt via `Sh-F9` where `^P` sat (F-MC-02) | **Real** | UX-02-03 |
| mouse B: findings-status-menu: click on a value does nothing (F-MB2-02) | **Real** | UX-02-01 |
| mouse B: New finding title edit swallows clicks (F-MB2-03) | **Real** (new path) | UX-02-09 |
| mouse B: findings list menu at 80x24 pushes Export behind `▾ 6 more` (F-MB2-13) | **Real** (UX-01-08 reserve) | UX-02-07 |
| kbB: map-cred-form n/a (no keychain) | **Not a regression**; the form now refuses with a reason (improvement, F-KB iter-01 fixed) | |
| kbB: node-menu 3→4, hit-detail 22→33 | **Counting differences**, not regressions | |

Everything else the testers listed as "better" is accepted; none of those need work.

---

## 2. Roadmap items

### P0

#### UX-02-01 · P0 · A click does what the key does: choice and add rows act on the first click (carries UX-01-10 #1/#2/#6, UX-01-16)
- **problem**: A mouse user cannot set a Ritual payload Type (single click only selects the row; `‹` steps forward, `›` does not, so there is no step back), cannot add a Transmuter operation (two single clicks leave `Recipe · 0 steps`), cannot set a Finding's Status/Severity by clicking the shown value (value words are dead; only a double click on the label opens a menu that draws 7 rows away), cannot toggle a Settings checkbox from its label, cannot open a Map param card from the 80x24 peek, cannot pick an Oracle backend. Surfaces: Ritual form rows (`tools/ritual/mod.rs` Click vs DoubleClick), Transmuter catalog (`recipe/mod.rs:3272`), Findings Detail rows, Settings fields, Map card/peek rows, Settings › Oracle. Mouse-only. Evidence: F-MC-07, F-MC-20, F-MB2-01/02/04, F-MA-08.
- **change**: one table, written into `docs/ux/interaction.md` as "What a click does", then applied to every row type:
  1. **Value rows** (a label then its choices: Ritual Type, Findings Status/Severity/CVSS version, Settings enum/bool/Oracle backend, Cast Settings opts): every choice is its own click target (`HitTarget::Button(Action …)`). A click on a choice sets it. `‹`/`›` step back/forward and **wrap**; a click on the label or the row's blank part opens a menu of all values, anchored directly under the row (not 7 rows below), the same menu `Enter` opens.
  2. **Booleans**: the whole row (label, box and `on`/`off`) toggles on one click, not only `[x]`.
  3. **Pick lists that add or open** (Transmuter Operations catalog, Map Params/URLs rows in the card and in the 80x24 peek, Scan Issues, Findings Evidence): the first click selects, a click on the **already-selected row** (or a double click on any row) activates, same as Enter. The pane footer/hint shows both: `Enter or click again adds`.
  4. The first click on a control inside an unfocused pane focuses the pane and runs the control (already true for Settings buttons; extend to value rows).
  5. Settings › Oracle: the three backends are choice buttons; picking one that needs consent opens the existing consent dialog; the pane text `Turn it on in Settings › Oracle` becomes a link running `go to Settings › Oracle`.
- **consistency rule**: *Click = same result as the key. A value is clickable per value; a list activates on a second click on the selected row; no action exists only as a double click.*
- **acceptance criteria**: mouse-only tester, no key events: sets Ritual Type to each of the three values in ≤2 clicks each and back; adds a Transmuter step in 2 clicks (select, click again) and after a 1-click `+ Add` is absent; sets a Finding Status in 1 click on the value; opens a Map param card from the 80x24 peek in 2 clicks; reaches the Oracle consent dialog in ≤5 clicks from Signals; a headless test per row type asserts the Click-only path runs the same `Action` as Enter. No tester reports "needs a double-click" for these.
- **touches**: `tools/ritual/{mod,form,render}.rs`, `tools/transmuter/recipe/mod.rs`, `tools/findings/{mod,detail,render}.rs`, `tools/settings/*`, `tools/oracle/*`, `tools/target/surface*.rs` (card + peek), `hit.rs` (prefer `Button`), `docs/ux/interaction.md`.
- **risk**: A click that now acts can act by accident: Findings Status is undoable (menu choice), Settings writes go through the existing dry-run + write queue; destructive rows keep their own confirms. Oracle consent is unchanged (still a dialog; the restart rule stays, the dialog says so).

#### UX-02-02 · P0 · Wrong or lost data after an action (RC2)
- **problem**: see RC2. Keyboard and mouse. Evidence: F-KC-09, F-KC-14/15, F-KA-08, F-KA-11, F-KC-12, F-KB-04/F-MB2-14.
- **change**:
  1. **Cast Settings refusals never move focus or touch state.** `selection_layers`/`open_edit`/`open_transmute` must not toggle `settings.open` or change pane focus when they refuse; a refusal is a toast only. `e`/`t`/`edit decoded` are bound in `[cast_settings]` only; while focus is in a text editor they are text. Regression test: select `GET` in the request, open Cast Settings, run `EditDecoded` (refused), press `t`: request bytes unchanged.
  2. **Ritual**: the header count (`Payloads · N requests`) and the number of result rows come from the same `AttackPlan::total()`; find where results double (every second row an empty payload: a baseline/control row per request?). If a baseline row is intended, say so in the header (`6 requests + 6 baseline`) and style it muted; otherwise remove it. On `esc` of the scope confirm the progress line shows `not started · N results kept`, not `0/0 · idle`.
  3. **API key**: Settings save of the endpoint refreshes the live driver config (and `account()`) before the key entry can run; the key row's state is read from one place (box and row agree). `set_api_key` with no account says `Save the model endpoint first` and does not claim it is unset when it is set. Test: save endpoint, then key, with `HEXE_KEYCHAIN=memory`.
  4. **Secret fields** (Oracle token, API key, credentials) are masked immediately after entry; `v` toggles; row and status line use the same word (`v show` while masked). Never draw an entered secret unmasked by default.
  5. **Recast context line** is built from the shown request after a redirect follow (method and path), with the history position/attempts strip updated.
  6. **Map scope truth**: after the last include rule is removed, the context line drops `in scope N`, the host card says `host · not in scope` (`warn`), and the empty Scope view says `No scope rules yet · + Include adds one` (UX-01-12 #1 carry).
- **consistency rule**: *A refused action changes nothing. One source for a count or a state; a secret is masked unless the user asked.*
- **acceptance criteria**: tests as listed; qa-tester repeats F-KC-09 and F-KC-14 and the API key path with no discrepancies; `grep` of the lens shows no unmasked secret after an entry in a capture.
- **touches**: `tools/recast/settings.rs`, `tools/recast/mod.rs` (context line source), `tools/ritual/{mod,results,setup}.rs`, `hexe-core/src/ritual/attack.rs` (read only unless the doubling is in the engine), `engine/apprentice_driver.rs`, `tools/settings/api_key.rs` and secret field widgets, `tools/target/*` scope state.
- **risk**: Ritual doubling may be in the engine (core); if so the fix needs a core regression test and a note in `ritual.md`. No keys change.

#### UX-02-03 · P0 · The hint cluster has fixed anchors; startup and stale toasts stop hiding hints (carries UX-01-06)
- **problem**: see RC4. A habitual click on the palette cell halts the Apprentice; `^G go to` is absent at 80x24 until a row is clicked; `Recording the example session…`/`Loading plugins…`/stale toasts hold the line for seconds (F-MC-02, F-MA-02, F-MA-13, F-MA-21, F-MB2-05, F-MB2-10, F-KC-04, F-KB-15, F-KA-06, F-MC-11). Mouse and keyboard (hint discovery).
- **change**:
  1. **Anchors are the right-most, fixed cluster in every state, not only during a toast**: `^G go to · ^P palette · Space menu` in that order, right-aligned to the same cells whatever the left text or tool hints are (`M-; menu` replaces `Space menu` where Space is text, as today). Tool hints sit left of the cluster and give way first. The Apprentice window and every overlay with its own hints draws them to the left of the cluster too, so `Sh-F9 halt`/`z open` never occupy an anchor cell. At 80 columns the cluster is shown from the first frame; `Space menu` drops first, never `^G`.
  2. `F8 mode` (`shell.mode_menu`) joins the cluster's give-way rank directly after the anchors at ≥80 columns (F-MC-11, F-MA-21).
  3. **Progress is not a toast**: `Recording the example session…`, `Loading plugins…` render as a muted left indicator that clears when the work ends (carries UX-01-06 #2). Stale toasts clear on lens change and when the event they describe ends: `Scanning…` at scan end; `Can't add a credential` on leaving the credentials view; `Read-only message` on leaving the message (F-KA-06).
  4. **Toasts that name where to go are links**: `✓ Created F-1 · {findings.show} goes there`, `Sent to Recast #1 · {recast.show} shows it`, `Sent to Ritual #1 · {ritual.show} shows it` (the Ritual toast gets the missing hint, F-KC-07; the key is the live keymap's, never hard-coded). Click runs the named action.
  5. **`Sh-F9 halt` is not a one-click target next to anchors**: in the window, `halt` is a button inside the window frame (`[ Halt ]`), and the status hint remains as text only.
- **consistency rule**: *Anchors never move and never disappear; a toast is information; a toast that names a place is a link; progress is an indicator, not a toast.*
- **acceptance criteria**: a hit-map test at 80, 100, 120 and 160 columns asserts `^G go to`, `^P palette` and `Space menu` rects are **identical** (same x) across: initial state, a toast, `A set`, `‹ back`, the Apprentice window, an opened exchange; clicking the palette cell never halts; the `Created F-1` toast opens Findings in 1 click; a screen test shows no stale `Scanning…` after the scan ends.
- **touches**: `ui/status_bar.rs` (`draw_hint_row`, `anchor_hints`, the left-text layout), `toast.rs`, `app.rs` (startup progress), `apprentice/app_window.rs`, call sites of those toasts, `docs/ux/shell.md` Part 3.
- **risk**: **Spec conflict** (extends iter-01's item): `shell.md` Part 3 and `toast.rs` say a toast replaces quick-action hints; this fixes the anchors in all states. Reasons: mouse reach, a halted agent from a misclick. Budget: cluster is 33 cells; below 64 columns `Space menu` drops, `M-; menu` is shown instead.

#### UX-02-04 · P0 · The context line keeps its filter chips at the default size, and an active filter is always named (RC5)
- **problem**: In the example project at 120x40 the context line shows `Traffic ▾ proxy ▾ · 127.0.0.1:9002  / filter…  20 flows` with no `2xx…5xx static scope`; the tutorial tells the user "Or click 5xx" and the target is not there. After a `4xx` filter via the palette, nothing names the filter and there is no `clear` (F-MA-01, F-KA-05, same at iter 1). Mouse and keyboard; default size, Traffic.
- **change**:
  1. Give-way order for the Traffic context line at 100-149 columns (list column ~62): drop in this order, first to go first: ` flows` suffix, folded crumbs (`127.0.0.1:9002`, they stay reachable from the row menu and the `▾` view menu), the idle `/ filter…` text shortened to `/`, `static`, `scope`, then the chips. **The five quick filters `2xx 3xx 4xx 5xx` are not dropped while the idle filter prompt or a crumb is still drawn.**
  2. **Any active filter** (a status chip, `static`, `scope`, typed text, a palette-set filter) is drawn on the line as a **chip with a glyph in all colour modes** (`● 4xx`, `✕` on hover) plus a `clear` chip, and ranks above crumbs and above idle chips. The count reads `4 of 20 flows`. This is the `UX-01-07 #2` rule for state (not colour only).
  3. The tutorial's "click 5xx" step anchors on whichever chip is shown at that size; its test at 120x40 in the example project must find it.
- **consistency rule**: *State is named on screen; give-way drops decoration before controls and idle things before active things.*
- **acceptance criteria**: at 100, 120 and 149 columns the example project's Traffic line shows `2xx 3xx 4xx 5xx` (snapshot); activate `4xx` by palette then by click: both show `● 4xx` and `clear`; clicking `clear` restores `20 flows`; the tutorial headless run at 120x40 passes the Traffic chapter with the chip anchor.
- **touches**: `shell/context_line.rs` (`fit`, give-way constants), `tools/proxy` and `tools/logger` `LensData::context_line`, `shell/levels.rs`, `docs/ux/shell.md` L7 give-way paragraph, snapshots.
- **risk**: The line is dense at 100-149; crumbs losing priority is a spec change to L7 (document it). 80-column behaviour must not regress (chips were shown there).

### P1

#### UX-02-05 · P1 · The tutorial can be driven by keyboard and fits small screens (RC6, RC12; carries UX-01-09)
- **problem**: Callout buttons have no key; the last card took 26 palette actions; the map's `[ Start over ]` cannot be focused; at 80x24 the step is a one-line strip with the words cut; Press steps for Space/palette only complete after the overlay is closed and the text does not say so; `Esc back · Esc leave` shown together (F-KA-01, F-KA-02, F-KA-18, F-MA-11, F-MA-14, kb/ms tutorial-last, tutorial-not-yet). Keyboard and mouse.
- **change** (no new default chord; the user's keymap pass is respected):
  1. A **Tutorial menu** quick menu (L19-L21 pattern: `surface`, `border_focus` frame, one underlined accent letter per row, `Esc` closes, own keymap context `[tutorial_menu]`, every row an `Action`): ` Tutorial ` with rows `n` next, `b` back, `s` skip, `m` show me, `p` map, `x` end tutorial. Opened by the existing Go-menu row `k` (relabelled `Tutorial…` while a tutorial is running; unchanged `Start the tutorial` / continue behaviour otherwise), and by a clickable `^G k menu` hint drawn inside the callout. Actions `tutorial.next/back/skip/show_me/map` already exist; rows show the live key if the user has bound one.
  2. The tutorial map: Tab/arrows reach `[ Start over ]` and `[ Close ]`; focus is drawn bold+underlined.
  3. Callout at 80x24: use the **callout form** and, when no free spot, the **one-line form** per `tour.md` (title, words, buttons); the three-row strip only when no row is free. The chapter name and `leads found N of 3` keep a muted line or fold into the title (`Traffic · 1 of 3`). The tutorial test asserts the words are not truncated by `…` at 80x24 for every step (extend the existing check).
  4. Press steps whose action opens an overlay (`shell.space_menu`, `app.palette`, `app.help`) **complete when the action runs**, per `tour.md` §6.2, not when the overlay closes; if the current behaviour is deliberate, the step text says `then Esc`. Pick one and test it.
  5. The tutorial status line shows one cue: `Esc leave` (not `Esc back · Esc leave`) unless an overlay is open.
- **consistency rule**: *Every clickable button has an action id, a palette row and a visible menu route; the tutorial is never harder to drive than the tool it teaches.*
- **acceptance criteria**: keyboard-only tester reaches the last card in ≤12 actions via the menu; reaches `[ Start over ]` by Tab; at 80x24 every chapter step shows the full words (headless test); a Space-menu Press step completes on opening.
- **touches**: `tutorial/*`, `ui/tutorial.rs`, `shell/quick_menu.rs` (new menu), `assets/keymap.default.toml` (new `[tutorial_menu]` context, no chords), `docs/ux/tour.md`, `docs/ux/keybindings.md` (context row, no chord).
- **risk**: **Spec note**: `tour.md` leaves `tutorial.next/back/skip/show_me` chords "to be decided by the user" (C44); this item gives them a menu route and adds none. Tutorial checklist rows: Main tutorial `none` (tool-tour of the tutorial itself is out); Last card `tutorial.menu`.

#### UX-02-06 · P1 · The palette finds the right action, and file/project actions do not live only in it (RC11; carries UX-01-11, UX-01-05)
- **problem**: `4xx` ranks Ritual first and Enter leaves the lens (F-KA-04); `note` ranks Oracle; Open/Recent project, Save project as and `New project…` need about 250 wheel notches, and the picker's `New project…` is not clickable (F-MA-05, F-MA-06, F-MB2-19, project-save-as).
- **change**:
  1. **Context-first ranking**: among equal matches, actions of the shown lens/tool rank first, then global, then other tools; when the first result belongs to another tool its row shows the tool name muted at the right (`Ritual`), and running it uses the existing go-to behaviour with a toast `Ritual › …` (it already navigates; say so).
  2. A `n/N` position and `▴ ▾` hints on the palette's top-right border; category headers are clickable chips (Navigation, Tools, Project, …) that jump; the wheel does not wrap (UX-01-11 remainder).
  3. A **Project** block in the Space menu's App column (`projects…` row, opens a small menu: Open project…, Recent projects, New project…, Save project as…, Close example); also a row under `Go to ▸` is not needed. Rows without letters are allowed (all `[leader]` letters are taken) but reachable (UX-02-08 #5).
  4. In the project picker the `New project… creates one` line is a button (opens the name field, which then needs typing: documented `text-input-required`).
- **consistency rule**: *Searching never throws the user into another tool without naming it; no action is palette-only.*
- **acceptance criteria**: `4xx` + Enter in Traffic toggles Traffic's filter; `Open project` reachable in ≤3 clicks without the palette; palette shows `12/260`; a category chip reaches Tools in ≤2 clicks.
- **touches**: `palette.rs`, `ui/overlay.rs`, `shell/app_quick.rs` (Space App column), `project_picker.rs`, `project.rs`, `docs/ux/menu-layout.md`.
- **risk**: Ranking tweaks change palette snapshots. A new Space block adds rows to a fixed-composition menu (`shell.md` Space composition): update the spec.

#### UX-02-07 · P1 · Menus fit, are titled with their object, and open where you are (RC8; carries UX-01-08)
- **problem**: Findings list menu starts with `No pivots here` and blank rows; scan task, Comparer item and column menus carry the wrong or no title; Findings status menu draws 7 rows away; Transmuter panel menu at row 4 when opened by keyboard; no wheel scroll in menus; letter jump does not reach `Convert selection`; the `Status` header label overlaps the Path column's hit rect (F-KB-10, F-MB2-13, F-KB-13, F-MC-17, F-MA-03, F-MA-04, F-KB-06, F-KC-23, F-KA-15).
- **change**:
  1. **Reserve pivot height only for kinds that have pivots** (request, host, service, endpoint, param, finding that links a request). A menu for a task, Findings list, column, canary, extension row, panel reserves none and has no `No pivots here`. Where a pivot kind is empty it shows one `No pivots here` row, not seven blanks, after the load finishes (the reserved height is kept only while loading).
  2. Titles: scan task `#3 · <check>`; Comparer item `#1 · <label>`; column menu `Status`; finding `F-1`; canary label; the title names the object, never a neighbour (`request #21` for a task is a bug).
  3. A menu opened from the keyboard anchors at the focused row or panel (list: under the selected row; panel: the panel's top-left); the Findings status/severity menu opens directly under its row.
  4. The wheel scrolls a menu that has `▾ N more`; `PgUp/PgDn/Home/End` work.
  5. **Letter jump**: a letter jumps to the first row whose label starts with it, case-insensitive, taking submenu rows into account (`C` finds `Convert selection ▸`); the row's own underlined accelerator letter stays the one that runs it.
  6. The `Status` header label's hit rect is the label's drawn width (no overlap with Path); verify all header cells at 80 and 120 columns.
  7. Disabled rows show `·` plus the reason and are skipped by arrows (UX-02-09 covers their cue).
- **consistency rule**: *A menu is titled by the thing it acts on, never reflows, and opens where the user is looking.*
- **acceptance criteria**: Findings list menu at 80x24 shows Export/Import without `▾ N more` (≤14 rows); scan task menu title is the task; a keyboard-opened panel menu is inside its panel (test via the recorded rect); `C` in the Recast editor menu lands on `Convert selection ▸` (1 key); right-click at any header column offset opens the menu of the column under the pointer (property test over the header cells).
- **touches**: `menu.rs`, `menu/`, `app.rs` (`open_menu`/`reserve_pivots`), `tools/findings`, `tools/scanner`, `tools/comparer`, `tools/transmuter`, `tools/proxy/render.rs` (header rects), `ui/menu.rs`.
- **risk**: **Spec conflict kept small**: `menu-layout.md` §7.2 says the pivot section leads the menu; order is unchanged. Only the reserved height changes, and only where no pivots exist. If the user wants the old uniform height, the alternative is `PIVOT_ROWS` per kind.

#### UX-02-08 · P1 · Existing actions get a visible route (RC6; carries UX-01-09/UX-01-05)
- **problem**: Several actions exist but have no visible route by key or by menu (F-KB-01, F-KB-02, F-KB-16, F-MB2-18, F-KA-12, F-KA-15, F-KC-01, F-MC-01, F-KC-11, F-KC-20, F-KC-24, F-MC-04, F-MB2-15, F-KA-10, F-KC-19).
- **change** (all by action id; no new default chord):
  1. **Apprentice `about`**: run `apprentice.about_menu` from the lens's `about` line by click, **Tab to the line + Enter**, a Space-menu row `about…`, and the palette row (today the row runs and nothing opens: fix the open); the menu is a quick menu (L19-L21).
  2. **Message view words** brief/raw/hex/render: `message.view_next`/`message.view_prev` actions (palette rows, status hint `<key> view` from the live keymap when bound, else `^P ›`); `Alt+V` in an opened exchange opens the view menu for the *message* (brief/raw/hex/render), not Traffic's.
  3. **Recast tab menu**: `recast.tab_menu` action (rename, duplicate, close, close others, Group…) via palette, Space row `tab…`, right-click on the context-line item; hint on the item.
  4. **Go menu**: a `l Dashboard` row (the lens chip exists, the row does not); plugin tab chip gets `▾`; the Map status line lists `M-V views` like other views; the Map node menu hint `<key> menu` (`shell`'s menu key) appears in the Map status line.
  5. **Space menu navigation**: `left`/`right` move between columns, `up`/`down` move within and across rows without letters, `Tab` stays; tool rows (`recipe details…`, `share string…`, `import recipe…`, `scan with nmap…`, `views…`, `modes…`) are reachable in ≤3 keys.
  6. **Settings sections**: `left`/`esc` in a section's fields returns to the section list; the section letters work there; the status line says so (F-KA-10).
  7. **Tier 3 run panel** has a `[ Close ]` and closes on outside click (F-MC-04); the Apprentice window status hints stay legible on first open (follows UX-02-03).
  8. **Insertion points** in an opened exchange: `F9 points` hint present; after a check is started the mode ends (follows UX-02-03 #? / UX-02-10) and the status line names the way out (`Esc leave`, clickable).
  9. **Recipe share**: `Share…` opens a `Share string` dialog that shows the string (selectable, `[ Copy ]`), instead of only toasting (F-KC-19).
- **consistency rule**: *Every action in the palette has either a visible key or a visible menu row; a clickable word has a palette row.*
- **acceptance criteria**: `apprentice.about_menu` opens in ≤3 keys and 1 click; message view words changed in ≤2 keys; Recast tab menu in ≤3; Dashboard in the Go menu; Space menu tool row reached in ≤3 keys at 80x24.
- **touches**: `tools/apprentice/mod.rs`, `apprentice/*`, `tools/proxy/peek.rs`, `shell/app_quick.rs`, `shell/lens.rs`, `tools/recast/*`, `tools/settings/*`, `tools/transmuter/recipe/*`, `docs/ux/keybindings.md` §3.11 (suggest, not assign: `message.view_next`, `recast.tab_menu`).
- **risk**: Provisional chords only; user decides. Space menu navigation changes are keymap context changes in `[leader]`.

#### UX-02-09 · P1 · One focus cue per pane, never colour alone (RC9; carries UX-01-07 #2-#9)
- **problem**: see RC9. Mouse and keyboard.
- **change**:
  1. Every list-like pane draws `▸` on its cursor row (muted when the pane is unfocused): canary list and Hits, scan Issues, Map card rows, Findings Detail rows, bench items.
  2. Ritual template positions are drawn with a reversed/underlined span **and** `§` markers at the ends in `none` and 16-colour modes (`area bg` stays in colour); the status line says `Template · 6 §`.
  3. Dialog buttons show focus with bold+reverse or `▸`, not hue only (`[ Start attack ]`, `[ Cancel ]`); a destructive default is `[ Cancel ]`, bold, and the status names what Enter does.
  4. Binary controls get a glyph in `none`/16 colours: platform tabs, Scry `Side by side/Unified`, view switchers (`●`/`○`).
  5. Disabled menu rows are `text_disabled` with `·`; enabled rows never use bold grey.
  6. `New finding` title: the placeholder is selected so typing replaces it; the field is drawn with an edit frame and `Enter save · Esc cancel` in the status line; a click elsewhere **commits or cancels visibly** instead of dropping silently (and never swallows the click, F-MB2-03). `Alt+Shift+F`/`findings.show` always lands focus on the list.
  7. After first run, the Traffic list has focus (`▸` visible) and `j` moves it (F-KA-22).
- **consistency rule**: *One cursor glyph per list-like pane; exactly one focus cue on screen; state is never colour alone.*
- **acceptance criteria**: a screen test per pane asserts exactly one focused pane rule and one `▸`; `none`-mode capture shows `§` on Ritual positions; new-finding title typed over the placeholder gives `XSS`.
- **touches**: `tools/canary`, `tools/scanner`, `tools/findings`, `tools/ritual/render.rs`, `dialog.rs`, `scry/`, `onboarding/`, `menu.rs`, `ui/overlay.rs`, `docs/ux/theme.md` §5, `shell.md` L6.
- **risk**: Snapshot churn in 16/none modes. `§` in the template is display only (raw bytes untouched: rule 2).

#### UX-02-10 · P1 · Stale state and mode exits repaint at once (RC3)
- **problem**: see RC3; keyboard and mouse. F-KA-19, F-MA-20, F-KB-03, F-MB2-11, F-MC-06, F-KB-14, F-MB2-15, F-MB2-17.
- **change**:
  1. `close_exchange`/`pop_top` keep (re-request) the selected row's preview record so the exchange column's `#id · source · time` header never disappears; the same for Logger.
  2. Scope view draws `Include (n)` from the first frame (initial layout pass shares the draw path that runs after a dialog).
  3. The `▎` change mark and any gutter derived state is computed in the same frame as the edit (recompute on `Apply`, not on next input).
  4. Insertion mode ends when a check starts (Enter in the dropdown); the status line shows the scan toast and `Esc` is no longer needed; clicking a point never leaves the mode silently.
  5. Scan task menu: `Cancel scan` is disabled with `finished` on a finished task and the `Del cancel` hint is shown only while it can run; a Canaries right-click keeps the pane's focus header while the menu is open.
  6. Add an invariant test helper: "after an action, the next frame equals the frame after one more redraw" for the surfaces above (catches lazy repaint).
- **consistency rule**: *The screen is a pure function of state at the end of the action; modes end where the work starts.*
- **acceptance criteria**: each F-id above has a frame test; qa-tester re-checks without extra clicks.
- **touches**: `tools/proxy/mod.rs` (`close_exchange`, `exchange_line`), `tools/logger/mod.rs`, `tools/target/*`, `tools/recast/*`, `tools/insertion.rs`, `tools/scanner/*`, `tools/canary/*`.
- **risk**: Keeping the preview record loaded costs one history fetch on back; bounded by the existing preview cache.

#### UX-02-11 · P1 · Mouse parity for keyboard-only starts, and dead ends say why (RC7; carries UX-01-10 #3/#8, UX-01-12)
- **problem**: see RC7. F-MB2-06, F-MB2-07, F-MB2-08, F-KC-02, F-MC-10, F-KB-05, F-KB-11, F-KB-17/F-MC copy.
- **change**:
  1. **Canary** `New canary` / `Rename` are framed dialogs with `[ Create ]` `[ Cancel ]`, `Enter`/`Esc` shown, and a click outside cancels visibly (not silently).
  2. **Disabled with reason, in place** (UX-01-10 #8): `[ Start ]` in the example project draws as `Start (not in the example project · open your own)` with `[ Open example… ]`/`project` link; `[ Retry ]` is only offered for retryable errors; `+ Run a tool` in the example says why and offers `[ New project… ]`; credentials `+ Add` names the keychain reason (done in iter 1 for cred-form; verify).
  3. **HEXE's browser** has a Space-menu row `browser…`, a Jobs context-line chip and a Settings › Browser row; each opens the browser confirm or `cannot start` with the reason (F-MB2-07).
  4. **Mark rows**: choosing it with nothing markable at this width/lens shows the mode in the status line and the line `nothing markable here · Rail needs 150 columns`; a markable surface shows `Mark rows` and `+` markers as spec'd.
  5. One **copy pass** for lens screens (UX-01-12 #3): the single lens-name table replaces `HTTP history`, `Logger`, `Site map`, `Proxy ›` in lens text; one proxy-address source for the context line, Held, quit and switch dialogs (the listener the proxy is bound to); the quit dialog wraps instead of cutting `(t…` (F-KA-14, F-KB-17, F-KC-26, F-MA-16, F-KC-08, F-MA-17, F-MA-18). Forget dialog: one Enter meaning (F-KA-20). New Cast and Quick Cast forms agree (`Enter next · Tab next field`), and the status line shows each form's own hints, not `Insertion mode` (F-KC-17).
- **consistency rule**: *Every empty or blocked state answers what it is, why, and what next, in lens-shell words.*
- **acceptance criteria**: canary created by mouse with `[ Create ]`; no `HTTP history`/`Logger`/`Site map` in a lens-shell capture grep; one proxy address string across the five places (test); `[ Start ]` in the example shows why before the click.
- **touches**: `tools/canary/*`, `tools/apprentice/*`, `tools/jobs/*`, `tools/settings/*`, `shell/lens.rs` (name table), `dialog.rs`, `startup/`, `tools/quick_cast*.rs`.
- **risk**: Copy snapshots change; classic shell strings stay.

### P2 (not in this pass's must-ship set)

- **UX-02-12 · P2** (carries UX-01-13) 80x24/79/62 layout pass: Settings Project/Files cut and Keymap status overlap, Findings choices cut without `…` (wrap to a second line), stray `▀` in the Map peek, param card rule gap and stray `creds –`, Cast Settings dropped at 79, `auto length` at 80, Space/prompt band full width (F-MA-07), Comparer toolbar duplicate `Modified`, `Delete finished handoffs` and `Overwrite saved Cast?` dialog text cut, Recast hook note.
- **UX-02-13 · P2** Verify against spec: Tier 3 panel opens on `Plan` (F-KC-05), `5xx` etc. Held `proxy` word vs `127.0.0.1:8080` at 160 (F-MA-17, if not fixed by UX-02-11), WebSocket/Held-leave n/a; `render-states` cannot be reached (F-KA).
- **UX-02-14 · P2** (carries UX-01-14) small copy: Settings section letter legend (F-MA-19), `body search` placeholder and `/ filter…` vs `; search bodies` reopening the wrong field (F-MA-10), Findings Merge picks (no duplicates list, F-KB-09, F-MB2-16: a `Duplicates ▸` row), canary `F2` hint (F-KB-11), sockets/all/proxy context line consistent (F-KA/KB-13), Findings Tab order stable (F-KB-08).

---

## 3. Out of scope / deferred

| Finding | Why |
|---|---|
| `Start the Apprentice at Tier 2?` confirm (F-KC-06, F-MC-03) | Open question for the user; `apprentice.md` has pending-send confirms only. |
| `Cast group?` / `Follow redirect?` confirms (F-KC-11, F-MC-08/09) | Follow `recast.md` B.6.2 and C.10 (out-of-scope members / risky hops only). The single-cast scope confirm is still owed (design note §11.1): **ask the user** whether it is in the next pass. |
| Held leave confirm (F-KA-07, F-MA-12) | `intercept.md`: nothing leaves until the user acts. |
| `tip.dismiss_forever` / tour-card key (F-KA-23) | Tips never take a key; default key is the user's keymap decision (C49). |
| Live tip wording `palette ›` (F-KA-03) | Spec fallback; resolves when keys are chosen. |
| Terminal `(detected)` (F-MA-22) | Harness `TERM`; re-check on a real terminal. |
| Tier 2 bind failures | Test environment. |
| n/a surfaces (WebSocket rows, Oracle live interactions, tool runs, keychain forms, browser launch, Apprentice cards, local model, recast in-flight) | Need installed tools, a keychain, an MCP client or a model: ask for a tool-equipped profile again. |
| Plugin `Hosts seen` stays `0 rows` (F-KB-21) | Demo plugin data / 403 through the proxy; plugin owner. |
| `text-input-required` surfaces (typing) | By definition for a mouse-only tester; keyboard coverage exists. |
| F-KB-17 `Settings: Settings: Browser`, help `Here: global > …` (F-KC-03) | Folded into the UX-02-11 copy pass only if cheap; otherwise P2. |
| Find a mouse path for the project name field `text-input-required` | Needs typing. |

## 4. Spec conflicts to raise

1. **UX-02-03**: `shell.md` Part 3 / `toast.rs` (toast replaces quick-action hints). Anchors become fixed in every state (iter-01 conflict 1 extended). Reason: a misclick halted the Apprentice; hints vanish for seconds.
2. **UX-02-04**: `shell.md` L7 give-way order: crumbs and the idle filter prompt now give way **before** the quick-filter chips at 100-149. Reason: the default size lost the controls the tutorial names.
3. **UX-02-06 #3**: `shell.md` Space composition gains a `projects…` block (rows without letters).
4. **UX-02-07**: `menu-layout.md` §7.2 pivot section stays first; only its reserved height now depends on whether the kind has pivots. No order change.
5. **UX-02-05**: `tour.md` one-line form / strip rule (80x24 deviation is fixed in code, not in the spec); `tutorial.next/back/skip/show_me` chords stay open (C44), reached by a menu, not a chord.
6. **User decision owed**: single `[ Cast ]` scope confirm (`recast.md` B.6.2 note), Tier 2 start confirm (open), provisional chords for `message.view_next`, `recast.tab_menu` (§3.11).
