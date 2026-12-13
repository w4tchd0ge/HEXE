# Group 8: Ritual (`g08-ritual`)

Screens: `ritual-positions`, `ritual-payloads`, `ritual-options`, `ritual-results`, `ritual-view-strip`, `dlg-ritual-start`, `ritual-menu`.
Binary `hexe-before`, lens shell. Source paths are relative to `crates/hexe-tui/src/`. Captures are `captures/before/<id>/<WxH>__<state>`.
Live runs: instances `a08-a` (truecolor) and `a08-n` (NO_COLOR), one 9-request attack against the instance's own demo shop on 127.0.0.1:9000. Both stopped.

## Summary

1. The layout fits the work: four fixed views (Positions, Payloads, Options, Results) under one strip, the results table over request/response viewers, and nothing is clipped or broken at 80x24, 120x40 or 200x60.
2. The weak points are places where the screen does not show what it holds: a position added with nothing selected is invisible, the "add next payload" field is invisible while you type, and progress, row count and state text disagree or lie while paused.
3. Starting is one key from any view with no statement of the target on three of the four views; the only confirmations are for out-of-scope targets (not reached) and for replacing results, and that one breaks CONV-02.
4. The path from a Traffic row to the preloaded attack is three keys, but nothing on screen tells you which three: the toast's key hint is built on an unbound action and the Go menu's "Ritual, new item" leads to an empty tab.
5. 21 findings: 0 blocker, 5 major, 10 minor, 6 polish; 17 fix now, 4 need an owner decision. Three capture-index oddities were not reproducible (see "Could not verify").

## Works well, leave alone

- The view strip keeps `Positions Payloads Options Results N`, the request estimate (`9 requests`, `no positions`) and the Start / Pause / Cancel buttons on one row at every size; the buttons are clickable and carry their key (`ritual-view-strip/80x24__paused.txt`).
- Tab markers `↻` (running) and `⏸` (paused) on the tab title, so a background attack is visible from another tab (`ritual-results/120x40__paused.txt` row 1).
- `Close tab?` names the tab, the request and the loss, Cancel default, `Ctrl+W or Y closes it · Esc keeps it` (`dlg-ritual-start/80x24__close-tab-has-results.txt`). This is the CONV-02 majority form.
- `Esc` never cancels a running attack; it says how to (`mod.rs:2130-2137`).
- Empty states name the next key in full spelling: `No results yet / F4 starts the attack`, `No positions yet / Select text in the template and press Alt+A or Alt+U marks every parameter`.
- Filtered-to-nothing state: `Results · 0 of 9`, `No matching results / 9 hidden · x clears filters`, plus a `clear` chip (`ritual-results/80x24__filtered-none.txt`).
- `Enter` on a position row jumps to the template with that position selected (checked live); `Enter` on a result row moves into the request viewer.
- Positions survive NO_COLOR as reverse + underline (`ritual-positions/120x40__nocolor-points-added.ansi`: `/^[[4;7maccount^[[0m`); the active view chip is bold underlined there.
- Context-menu rows give reasons (`Quick Cast… nothing selected`, `Create finding from this  results only`) (`ritual-menu/120x40__template-menu-open.txt`).
- The out-of-scope dialog (code only, `mod.rs:676-696`) states the host and `N requests will be sent there`, Cancel default, a one-second grace, and the Start chord cannot confirm it.
- The live request estimate in the Payloads title and "Requests" block (`Payloads · 9 requests`, `Set 1: The list is empty`).

## Findings

### RITUAL-01  A position added with nothing selected is invisible
- Severity: major
- Screen: ritual-positions   Sizes: all (seen at 120x40)
- Evidence: `captures/before/ritual-positions/120x40__zero-width-point-invisible.txt`: after `Alt+A` with the caret at 1:1 and no selection the title reads `Template · 4 ¤` and the list gains `1 custom@0 custom · URL-encode chars`, but row 1 of the template is unchanged (`.ansi` line 5: only `account` has the position background). No toast. `tools/ritual/mod.rs:780-792` (an empty span at the cursor is inserted without a message). With Single this sends requests whose first bytes are the payload (`adminGET /account …`).
- Skill: Visual Hierarchy and Accessibility ("Pair status colors with text or shape"); State and Async Work (explicit operation state)
- Change: an empty position is drawn in the template as a visible mark at its place (the same in colour and without), and adding one says so: `Added an empty position at 1:1 · payloads are inserted there`.
- Acceptance: Traffic row 5, `Alt+I`, `Ctrl+G`, `1`, `Alt+A`: a mark is visible before `GET` in the `.txt` capture and the status row shows the toast.
- Bucket: fix now
- Files: `tools/ritual/mod.rs`, `tools/ritual/render.rs` (overlay sync)
- Verified by: live run + capture

### RITUAL-02  After adding a payload, the "add the next one" field is open but not drawn
- Severity: major
- Screen: ritual-payloads   Sizes: all
- Evidence: `captures/before/ritual-payloads/120x40__add-next-item-typing-invisible.txt`: the status row says `Ritual › Payloads … Esc cancel` (a field is open), `invisible` has been typed, and the screen shows only `▸  5  hidden-typing` followed by `+ Add item · or paste lines here`. The text appears as item 6 only after `Enter`. Cause: `mod.rs:1571-1576` reopens `Field::ItemAdd` but leaves the row cursor on the item just added; `render.rs:961-964` draws an input only on the selected row.
- Skill: Input, Focus, and Editing › Text fields; Visual Hierarchy (visible focus)
- Change: after `Enter` adds an item, the cursor and the underlined input are on the `+ Add item` row and typed characters show there.
- Acceptance: Payloads, `Down Down Enter`, type `a`, `Enter`, type `b`: the capture shows `▸` on the row under item 1 with `b` in it.
- Bucket: fix now
- Files: `tools/ritual/mod.rs`
- Verified by: live run + capture

### RITUAL-03  Start fires from any view with the target shown on only one of them
- Severity: major
- Screen: ritual-view-strip, dlg-ritual-start   Sizes: all
- Evidence: live: `F4` pressed on the Options view started 9 requests at once and switched to Results (`captures/before/ritual-results/120x40__running.txt`). The strip states the count before the start (`9 requests  ▶ Start F4`, `ritual-options/80x24__delay-set.txt` row 2) but the target row exists only on Positions (`ritual-positions/80x24__points-added.txt` row 3; absent in `ritual-payloads/*`, `ritual-options/*`, `ritual-results/*`). In-scope starts have no confirmation at any size of attack (`mod.rs:939-975`); only out-of-scope and replace-results ask.
- Skill: Input, Focus, and Editing › Destructive action ("Show the exact target and consequence; choose confirmation proportional to reversibility"); app-patterns "Batch operations with a reviewed target set"
- Change: the user sees where the requests go on every view before pressing Start, and a large attack is not one accidental key away.
- Acceptance: on Payloads, Options and Results the strip row reads `<host:port> · 9 requests  ▶ Start F4` at 80x24.
- Bucket: needs owner decision. Options: (a) show the target next to the estimate in the strip on all four views, no new dialog; (b) (a) plus a confirm (`Send 3,000 requests to host:port?`, Start default) above a threshold the owner sets; (c) always confirm. Recommend (a) now and (b) as the decision: sent requests cannot be taken back, but a 9-request run should stay one key.
- Files: `tools/ritual/render.rs` (`render_views`), `tools/ritual/mod.rs`
- Verified by: live run + captures

### RITUAL-04  `Replace N results?` uses the `Tab, Enter` key line and names the wrong place
- Severity: major (CONV-02)
- Screen: dlg-ritual-start   Sizes: all
- Evidence: `captures/before/dlg-ritual-start/80x24__replace-results.txt`: `The requests stay in Proxy › HTTP history` / `Tab, Enter replaces them · Esc keeps them` / `[ Start attack ]   [ Cancel ]`. Live: `Enter` closes it with `Attack not started · results kept`; `Y` does nothing; `F4` again does nothing. `mod.rs:701-711` (`accelerators = false`, no trigger). The sibling `Close tab?` in the same file uses `Ctrl+W or Y closes it · Esc keeps it`. The body's place name is also wrong: Ritual rows are not in the proxy list (`tools/proxy/render.rs:523` prints `Recast and Ritual requests are in Logger`; under the lens that is Traffic › all).
- Skill: Input, Focus, and Editing › Destructive action; CONV-02 (local fix), CONV-11 for the name
- Change: the dialog reads like every other Cancel-default dialog: `F4 or Y replaces them · Esc keeps them`, and the body says what is lost and where the requests remain in the screen's own words (`The 9 result rows are replaced · the requests stay in Traffic › all`).
- Acceptance: with results, `F4` then `Y` starts the attack; `F4` then `Enter` keeps the results; the key line names only keys that do that.
- Bucket: fix now
- Files: `tools/ritual/mod.rs:701-711`, `tools/ritual/tests.rs:698`
- Verified by: live run + capture

### RITUAL-05  After "Send to Ritual" nothing says how to reach the new tab
- Severity: major (pivot path)
- Screen: ritual-view-strip (toast), ritual-positions   Sizes: all
- Evidence: `captures/before/ritual-view-strip/120x40__toast-sent-to-ritual.txt` last row: `✓ Sent to Ritual #2`, and the user stays in Traffic. The toast's key tail is built on an action with no default binding and is therefore always dropped: `mod.rs:719` `"Sent to Ritual #{id} · {{tab.select.4}} shows it"` (keymap.md §6: `tab.select.4` unbound). Recast's toast names its key (`Alt+Shift+R shows it`). Live: the shortest path is `Ctrl+G` then `1` (the Go menu lists the tab under `Bench` as `1 GET /account`, with no word that it is a Ritual tab); the row a new user picks, `Ritual, new item`, makes an empty second tab, after which `Alt+,` is needed. Total from a Traffic row to the template: 3 keys if you know, 4 to 5 if you do not; no copy-paste.
- Skill: Input, Focus, and Editing ("Keep essential instructions visible"); owner's rule: pivot in few steps
- Change: the toast ends with keys that exist (`✓ Sent to Ritual #2 · Ctrl+G then 1 shows it`, or the Go-to-Ritual chord once the owner binds one), and the Bench rows in the Go menu say which tool they belong to (`1 Ritual · GET /account`).
- Acceptance: Traffic row 5, `Alt+I`: the toast names a key sequence; pressing it shows `Ritual  1 GET /account` with the template filled.
- Bucket: fix now (toast text and Bench row label). Whether a send should switch to the tab is the owner's rule 9 ("opens a preloaded tab") and is app-wide with Recast: left to the Recast/shell groups.
- Files: `tools/ritual/mod.rs:715-722`, `shell/app_quick.rs` (`go_rows`)
- Verified by: live run + capture

### RITUAL-06  Progress, row count and table disagree while an attack runs
- Severity: minor
- Screen: ritual-results, ritual-view-strip   Sizes: all
- Evidence: `captures/before/ritual-results/120x40__running.txt`: row 1 `2 results`, strip `Results 2 … 1/9`, bar `█░░░░░░░░░ 1/9 · running`, two table rows. `…__paused-statusbar.txt`: `3 results` / `2/9 · paused`. Same in `ritual-results/80x24__paused.txt` (`8 results`, `7/9`). Two counters: `progress.done` (`render.rs:586`, `:1465`) and `results.total()` (`render.rs:510`, `:536`).
- Skill: State and Async Work; app-patterns "Live Data" (stable units)
- Change: the done count never trails the rows on screen: `2/9` when two rows are listed.
- Acceptance: start a paced attack, capture mid-run: the number before `/` equals the number of rows and the `N results` count.
- Bucket: fix now
- Files: `tools/ritual/render.rs`, `tools/ritual/mod.rs` (progress update)
- Verified by: live run + captures

### RITUAL-07  A paused attack is called "running"
- Severity: minor
- Screen: ritual-results   Sizes: all
- Evidence: `captures/before/ritual-results/120x40__paused-f4-says-running.txt`: strip `4/9 · paused  ▶ Resume M-P`, status row `Attack running · Alt+K cancels` (after `F4`; the same toast after `Esc`, checked live). `mod.rs:947-949`, `:2130-2137`. This is the capE oddity: it is a toast answering `F4`/`Esc`, not a standing status text.
- Skill: Input, Focus, and Editing (footer true in this state)
- Change: while paused the toast reads `Attack paused · Alt+P resumes · Alt+K cancels`.
- Acceptance: `F4`, `Alt+P`, `Esc`: the status row contains `paused` and `resumes`.
- Bucket: fix now
- Files: `tools/ritual/mod.rs`
- Verified by: live run + capture

### RITUAL-08  The results table does not say which position a row tested
- Severity: minor
- Screen: ritual-results   Sizes: all
- Evidence: `captures/before/ritual-results/120x40__finished-viewer.txt`: rows `1 admin 401`, `4 admin 302`, `7 admin 200` differ only by status; the Payload column is 60 cells of blank at 120 and over 120 at 200 (`200x60__finished.txt`). The position is found only by reading the request viewer (`GET /admin` vs `Cookie: sid=admin`). `results.rs:676-679` prints payloads only.
- Skill: Choose the Layout from the Work (keep the needed data in view)
- Change: a Single or Mirror row names its position in the free room of the payload column: `admin  → sid`.
- Acceptance: 3 positions × 3 payloads, finished: rows 1, 4, 7 show three different position labels at 80x24.
- Bucket: fix now
- Files: `tools/ritual/results.rs`, `tools/ritual/render.rs`
- Verified by: captures + live run

### RITUAL-09  The form's own keys are in no footer, help group or menu
- Severity: minor
- Screen: ritual-payloads, ritual-options, ritual-positions (list)   Sizes: all
- Evidence: `ritual-payloads/80x24__data.txt` last row: `F4 start · M-Right view · ^P palette · M-; menu` with the cursor on an item. Live: `Enter` edits, `←/→` cycle `‹ … ›`, `Del` removes an item or position at once, `Space` toggles, `Shift+↑/↓` reorder; the help overlay's `Here: global > ritual > list` lists none of them and lists `Pivot .` and `Search /`, which do nothing on a form (live help capture, this report's run). Hard-coded at `mod.rs:1671-1684`, `:1748-1754` (keymap.md §7). `Del` on an item has no confirm and no "removed" toast.
- Skill: Input, Focus, and Editing ("Show a short footer for currently available actions and a contextual help view")
- Change: on a form row the status hints start with the row's keys (`Enter edit · Del remove · ←→ change`), the help overlay has a "Ritual forms" group, and `Del` answers `Removed "guest"` (with undo if one exists).
- Acceptance: Payloads, cursor on item 2, 80x24: the last row contains `Del remove`; `F1` shows the group.
- Bucket: fix now (hints and help for existing keys; no new chord)
- Files: `tools/ritual/mod.rs` (hints), `help/`
- Verified by: live run + capture

### RITUAL-10  A form shows no row cursor until the first key
- Severity: minor
- Screen: ritual-options, ritual-payloads   Sizes: all
- Evidence: `captures/before/ritual-options/120x40__defaults.txt` and `ritual-payloads/120x40__empty.txt`: the pane is focused (`━ ▸ Options ━`) and no row has `▸`. Live: `Enter` in that state edited `Concurrency`, so a row is selected but not drawn. `render.rs:960` (`selected = focused && state.selected == k && row.selectable()`).
- Skill: Visual Hierarchy and Accessibility (visible focus)
- Change: entering Payloads or Options shows `▸` on the first editable row.
- Acceptance: `Alt+→` to Options: `▸Concurrency   8 at once` in the `.txt` capture.
- Bucket: fix now
- Files: `tools/ritual/form.rs`, `tools/ritual/mod.rs`
- Verified by: capture + live run

### RITUAL-11  Result filters have a click target and a palette row but no key or menu row
- Severity: minor (CONV-22)
- Screen: ritual-results, ritual-menu   Sizes: all
- Evidence: chips `2xx 3xx 4xx 5xx error match` in `ritual-results/80x24__finished.txt` row 4; `ritual.filter.2xx…` have no default binding (keymap.md §6, ritual (22)); the results menu has no filter rows (`ritual-menu/80x24__results-menu-open.txt`); the footer shows `s sort` only. `x` clears a filter you cannot set from the keyboard without the palette. The same holds for sorting by a chosen column (click on a header; `s` only cycles).
- Skill: Input, Focus, and Editing › Mouse support (match keyboard actions)
- Change: the results context menu gets a `Filter ▸` submenu with the six chips (`✓` when on), so the keyboard reaches them through `Alt+M`.
- Acceptance: `Alt+M` on a result row lists `Filter ▸`; choosing `4xx` shows `Results · 2 of 9`.
- Bucket: fix now (menu rows; chords are the owner's)
- Files: `tools/ritual/mod.rs:2215` (results menu)
- Verified by: capture + keymap

### RITUAL-12  `Enter` on a `‹ … ›` row changes the value
- Severity: minor (CONV-05)
- Screen: ritual-options, ritual-payloads   Sizes: all
- Evidence: `ritual-options/80x24__delay-set.txt` (`Delay ‹ fixed ›` reached with `Enter`, per capE); live: `→` does the same. On the neighbouring rows `Enter` opens a text field, so the same key edits one row and silently changes the next.
- Skill: Input, Focus, and Editing › Basic navigation
- Change: `Enter` on a choice row opens the choices as a small list (or does nothing and the hint says `←→ change`); it does not change a setting by itself.
- Acceptance: Options, `Down`, `Enter`: `Delay` is still `‹ none ›` until a choice is confirmed.
- Bucket: fix now
- Files: `tools/ritual/mod.rs:1671-1684`
- Verified by: capture + live run

### RITUAL-13  A rejected option value is reported only by a toast
- Severity: minor
- Screen: ritual-options   Sizes: all
- Evidence: live: `Concurrency` `99999` `Enter` → status row `! Between 1 and 1024` for 6 s, the row keeps `▸Concurrency   99999` (`mod.rs:1580-1583`). conventions.md §1.7: form errors sit by the field.
- Skill: Input, Focus, and Editing ("Durable errors need a retrievable location")
- Change: the limit stays next to the field while the value is invalid (`99999 · between 1 and 1024`, danger colour plus `!`).
- Acceptance: enter `99999`, wait 10 s, capture: the row still shows the limit.
- Bucket: fix now
- Files: `tools/ritual/mod.rs`, `tools/ritual/render.rs`
- Verified by: live run

### RITUAL-14  `¤` is the screen's word for a position but is never drawn in the template
- Severity: minor
- Screen: ritual-positions   Sizes: all
- Evidence: `ritual-positions/120x40__points-added.txt`: title `Template · 3 ¤`, buttons `[Add point] [Clear points] [Auto points]`, footer `M-A add point`, and no `¤` in the request text. In truecolor a position is a `#4d2e12` background behind normal text on `#16181d` (`.ansi`: `48;2;77;46;18` around `account`), a 1.45:1 step between the two backgrounds. The module's own sketch shows `user=¤admin¤&pass=¤x¤` (`mod.rs:12`). NO_COLOR is fine (reverse underline).
- Skill: Visual Hierarchy and Accessibility ("Pair status colors with text or shape"); first-time legibility
- Change: a new user can see what `¤` refers to and can find positions at a glance on a dim screen.
- Acceptance: `.txt` capture of a template with 3 positions shows where they are without the `.ansi`.
- Bucket: needs owner decision. Options: (a) draw `¤` as overlay cells at both ends of each position (shifts text by display only; conflicts with the editor's 1 byte = 1 glyph rule); (b) keep the 1:1 text and add underline to the position cells in every colour depth, plus a legend line `§ = highlighted text`; (c) a gutter mark `¤` on lines that hold a position. Recommend (b) with (c).
- Files: `tools/ritual/render.rs`, `theme/mod.rs` (insertion style)
- Verified by: captures (`.ansi`) + live run

### RITUAL-15  An empty new tab does not say how to get a request into it
- Severity: minor
- Screen: ritual-positions   Sizes: all
- Evidence: `ritual-positions/80x24__empty.txt`: a blank template, `Target not set · Ctrl+L or click to set it`, and in the list pane only `No positions yet / Select text in the template …`. The helpful text (`{ritual.send_to} on any message sends it here`, `mod.rs:151-212`) is shown only when there is no tab at all, and `Go ▸ Ritual, new item` always makes a tab. Tab title `New attack` and `Attack ‹ Single ›` are the only words that say what Ritual does once the Tour box is dismissed.
- Skill: empty states (brief), Visual Hierarchy (meaningful labels)
- Change: an empty template shows, centred and muted: `Paste a request here, or press Alt+I on any request in Traffic` and one line saying what the tool does (`Ritual sends the request once per payload at each marked position`).
- Acceptance: `Ctrl+G`, `i` at 80x24: the template pane contains both lines; typing replaces them.
- Bucket: fix now
- Files: `tools/ritual/render.rs:681`, `tools/ritual/mod.rs:151-212`
- Verified by: capture + live run

### RITUAL-16  Local convention fixes on the strip, target row and table
- Severity: polish (CONV-01, CONV-12, CONV-13, CONV-16)
- Screen: ritual-view-strip, ritual-positions, ritual-results   Sizes: all
- Evidence and place: compact chords outside the status row: `^L edit` (`ritual-positions/80x24__empty.txt` row 3), `▶ Resume M-P  ■ Cancel M-K`, `▶ Start F4` (`render.rs:564-568` uses `primary_compact`). Buttons without inner spaces `[Add point] [Clear points] [Auto points]` (`render.rs:831`). Durations `0ms` (`render.rs:1165-1171`, no space, switches to seconds only at 10 s). Count formats `Results 9`, `9 results`, `9/9 finished` (strip) vs `9/9 · finished` (bar) (`render.rs:536`, `:610`).
- Skill: Visual Hierarchy (stable labels)
- Change: `Ctrl+L edit`, `▶ Resume Alt+P`, `[ Add point ]`, `0 ms`, and one state format (`9/9 · finished`) in both places.
- Acceptance: no `^`, `M-` above the last row in any Ritual capture; Time cells match `\d+ ms`.
- Bucket: fix now
- Files: `tools/ritual/render.rs`
- Verified by: captures

### RITUAL-17  At 80 columns the state word is cut before the chord labels are
- Severity: polish
- Screen: ritual-view-strip   Sizes: 80x24
- Evidence: `ritual-view-strip/80x24__paused.txt` row 2: `Results 8  7/9 · pa…  ▶ Resume M-P  ■ Cancel M-K`. `render.rs:627-641`: buttons are laid out first, the state gets what is left.
- Skill: Responsive Behavior (content priorities)
- Change: when room is short the buttons lose their chord text first (`▶ Resume  ■ Cancel`); `paused` stays whole.
- Acceptance: 80x24 paused: the row contains `7/9 · paused`.
- Bucket: fix now
- Files: `tools/ritual/render.rs`
- Verified by: capture

### RITUAL-18  The table gives no cue that rows are off screen
- Severity: polish (CONV-14)
- Screen: ritual-results   Sizes: 80x24
- Evidence: `ritual-results/80x24__finished.txt`: rows 1 to 8 of 9, nothing marks row 9 (the count `9 results` is three rows up). Live: `End` scrolls and row 1 leaves without a cue. Selection stays visible.
- Skill: Responsive Behavior
- Change: the pane title shows the window when rows are hidden: `Results · 1–8 of 9`, or the shared `↓ 1 more` cue.
- Acceptance: 80x24 finished capture contains `↓ 1 more` or `1–8 of 9`.
- Bucket: fix now
- Files: `tools/ritual/render.rs:1174`
- Verified by: capture + live run

### RITUAL-19  `▶ Start` looks available when there is nothing to send
- Severity: polish (CONV-16)
- Screen: ritual-view-strip   Sizes: all
- Evidence: `ritual-positions/80x24__empty.txt` row 2 `no positions  ▶ Start F4` with no target; `ritual-positions/80x24__points-added.txt` `0 requests  ▶ Start F4`. The button is bold accent in both (`render.rs:618-622`); pressing it only toasts (`Set the target first`, `Add a point first`).
- Skill: Input, Focus, and Editing (footer for currently available actions)
- Change: Start is drawn in the disabled text style while the estimate is `no positions` / `0 requests` or the target is unset; the click still gives the toast.
- Acceptance: `.ansi` of an empty tab: `▶ Start` is not bold accent.
- Bucket: fix now
- Files: `tools/ritual/render.rs`
- Verified by: captures

### RITUAL-20  `Send to Ritual` inside Ritual does not say it makes another tab
- Severity: polish
- Screen: ritual-menu   Sizes: all
- Evidence: `ritual-menu/80x24__results-menu-open.txt` and `120x40__template-menu-open.txt`: `Send to Ritual   Alt+I` on a Ritual result and on the template. `mod.rs:2224`, `:2126-2129` (opens a new tab).
- Skill: Visual Hierarchy (meaningful labels)
- Change: inside Ritual the row reads `Send to a new Ritual tab`.
- Acceptance: `Alt+M` on a result row shows that label.
- Bucket: fix now
- Files: `tools/ritual/mod.rs`
- Verified by: captures

### RITUAL-21  Position list labels repeat themselves
- Severity: polish
- Screen: ritual-positions   Sizes: all
- Evidence: `ritual-positions/80x24__points-added.txt`: `1 path[0] path · URL (path)`, `2 sid cookie · cookie`; live `1 custom@0 custom · URL-encode chars`. Kind, context and encoding are printed without labels, and the kind twice.
- Skill: Visual Hierarchy (labels)
- Change: one reading per row: `sid · cookie value`, `path segment 1 · URL-encoded`, `at 1:1 · empty · URL-encoded`.
- Acceptance: no row of the list contains the same word twice.
- Bucket: needs owner decision (wording is his; taxonomy labels are shared with Insertion mode). Options: (a) name + taxonomy label as Insertion's legend prints it; (b) name + plain-words kind; (c) leave. Recommend (a) for one vocabulary.
- Files: `tools/ritual/render.rs:781`
- Verified by: captures + live run

## Noticed, left alone

- The first-visit Tour box covers the top of the template and passes its dismissing key through (CONV-18); seen live on first visit to Ritual.
- The Tip strip `brief folds headers. Alt+Z toggles wrapping.` takes 3 of 24 rows on Positions at 80x24 (`ritual-positions/80x24__preloaded-no-points.txt`): tip-strip group.
- `Enter` on a result row focuses the request viewer and the status row's left part drops from `Ritual › Results` to `Ritual`: shared status-row composition.
- The dialog's backdrop status row is in the border colour (GLOBAL-10) in all three `dlg-ritual-start` captures.
- The help overlay prints the project's absolute path (`Project example · /home/user/.cache/…`): conventions §5, group 1.
- The 200x60 rail shows `Traffic 29` after the attack (20 proxy + 9 Ritual) while the Traffic › proxy list still says 20: Traffic group.
- View switching wraps (`Alt+→` on Results goes to Positions) and each tab remembers its view: fine, noted only.

## Could not verify

- capE "Enter after the last payload creates an empty item": not reproduced. An empty `Enter` on the add field ends adding (`mod.rs:1563`); live, five items stayed five and the estimate stayed `15 requests`. The extra item capE saw is more likely RITUAL-02 (typing into the undrawn field).
- capE "a new tab opens the target prompt unasked": not reproduced. `Ctrl+N` and `Go ▸ Ritual, new item` both show `Target not set · Ctrl+L or click to set it` with the template focused; capE's capture was taken after `Ctrl+L`. The prompt opens by itself only after `F4` with no target (`mod.rs:956-959`), with the toast `Set the target first · Enter sets it`.
- capE "Go ▸ Ritual, new item is the only way in": the Go menu's Bench block lists existing tabs (RITUAL-05).
- `Attack a host out of scope?`: not reachable under the localhost-only rule; read in code only.
- Hostile content: the group has no hostile captures and the example project refuses other origins; I did not run a `--temp` attack against the hostile origin. By code, payload and error cells go through `clean` (`render.rs:1309-1323`, `results.rs:676-690`) and the viewers are the shared editor (group 3). No OSC in any Ritual `.ansi` (capE's check).
- `Waiting for the first response`, `Not started / why`, table-full toast, retries and error rows, Cancel (`Alt+K`) and close-while-attacking: not exercised.
- `ctrl+shift` chords (kitty only) and real pointer hover; 16-colour rendering of positions and filter chips (NO_COLOR and truecolor checked).
- RITUAL-01 without colour: a zero-width position has no cells to reverse, so it is presumably invisible there too; not captured.

## Extra captures taken

- `captures/before/ritual-positions/120x40__zero-width-point-invisible.{txt,ansi}`
- `captures/before/ritual-positions/120x40__nocolor-points-added.{txt,ansi}`
- `captures/before/ritual-payloads/120x40__add-next-item-typing-invisible.{txt,ansi}`
- `captures/before/ritual-results/120x40__running.{txt,ansi}`
- `captures/before/ritual-results/120x40__paused-statusbar.{txt,ansi}`
- `captures/before/ritual-results/120x40__paused-f4-says-running.{txt,ansi}`
- `captures/before/ritual-results/120x40__nocolor-empty.{txt,ansi}`
