# Group 12: Jobs and Scanner (audit pass 2, tag `a12`)

Screens: `jobs`, `dlg-jobs-new`, `jobs-menu`, `jobs-browser`, `scans`, `scans-menu`, `dlg-scan-rerun`, `dlg-scan-cancel`, `mode-insertion`, `menu-insertion-checks`.
Binary `hexe-before`, lens shell. Paths are relative to `crates/hexe-tui/src/` unless they start with `hexe-core/`. Captures are `captures/before/<id>/<WxH>__<state>`.
Live instances: `a12-a` (`--example`, shop on 127.0.0.1:9013) and `a12-b` (`--temp`, proxy 23550). Both stopped. No external tool was run; every scan went to the instance's own demo shop.

## Summary

1. The path the owner cares about most is broken on this screen: a scan issue cannot be sent to Recast by the key or the menu row that offer it, and the dead menu row also removes the one pivot row that would have worked.
2. The issue detail pane takes focus but cannot be scrolled, so the highlighted evidence (in the response body) is never on screen. Its "request" view shows the response under a `request` title.
3. Feedback around a scan is thin or wrong: nothing visible when a scan is fired from insertion mode, a stale `Scanning…` toast after it has finished, no finish or issue toast, `Jobs 0` and an empty `tools` view while scan tasks exist.
4. `x` on the task list deletes every finished task and all issues at once, with no confirm, toast or undo.
5. Jobs itself is tidy; its form has a focus-order problem and stacks the command review on top of the form. Insertion mode works at all three sizes; marks have no use yet.

Counts: 32 findings. Major 9, minor 16, polish 7. Fix now 28, needs owner decision 4.

## Works well, leave alone

- Scan refusal: `Result  Scan refused · target … is not in scope` in the card plus a warning toast, before any probe (`scans/*rejected-out-of-scope`).
- The `Ran · #N` card: Result, Request, Point, Check, Recipe, caps and Target in one place, same at all three sizes.
- Task state glyphs `✓ ✗ ↻ ■` are backed by text in the card, and by a `State` column at 200 columns.
- Task menu rows that say why they are unavailable (`Cancel scan  not running`, `no job selected`).
- Rerun form: `was 6 of 12 requests · 6 issues` in the title, `in scope` beside Target, `[ Run as it was ]`.
- Checks menu title `param.value · 11 checks match`: it teaches the taxonomy at the point of use.
- Insertion mode bar: `INSERTION 2/9 param.value  Tab next · Enter checks · s repeat · m mark · Esc leave`. Hot point is a filled cell, so the cursor does not depend on the 1.45:1 candidate colour.
- Jobs empty states (example and own project) say what happens, name the key, and state the scope rule.
- The run review shows the exact argv and `Not in scope: 127.0.0.1 · runs only if you confirm (recorded)`, with Cancel as default.
- Help under `Here: global > scanner > list` lists all nine scanner bindings (`scans/120x40__help-here`).

## Findings

### SCAN-01  Send to Recast on a scan issue does nothing, and its dead menu row hides the working pivot
- Severity: major (top priority: the owner's main path)
- Screen: scans, scans-menu   Sizes: all
- Evidence: `scans-menu/120x40__issue-pivot-keyboard.txt`:
  ```
  ┃  Send                                 ┃
  ┃▸ → Send to Ritual                     ┃
  ┃  → Send to Comparer                   ┃
  …
  ┃  Send to Recast                Ctrl+R ┃
  ```
  `scans-menu/120x40__issue-send-to-recast-nothing.txt` last row after `End`, `Enter`: `Nothing to send · Alt+Shift+R goes to Recast`. `Ctrl+R` on the issue row gives the same toast.
  Cause, three places:
  - `tools/scanner/mod.rs:1400` puts `Action::SendToRecast` in the issue menu as a plain enabled item.
  - Scanner never handles that action: `handle` (`mod.rs:1414-1468`) and `command` (`mod.rs:543-590`) have no arm for it, so it falls through to the app's catch-all `app.rs:3846-3852`, which only toasts.
  - Because the menu "already offers" `SendToRecast`, `menu.rs:1120-1143` (`pivot_entries_for`) drops the pivot `→ Send to Recast` and also `→ Open in Recast (for insertion points)` (both map to `SendToRecast` in `pivot_equivalent`, `menu.rs:1105-1114`). Those pivots do work: `app.rs:3055-3070` loads the row and opens it in Recast. `hexe-core/src/graph/derive.rs:1102-1127` derives all four.
- Skill: Input, Focus, and Editing ("Show a short footer for currently available actions"); owner's rule: finding or scan result to a ready request in very few steps.
- Change: on an issue row, `Ctrl+R` and the menu row open the issue's evidence request (the probe that matched, payload in place) as a new Recast tab and toast `✓ Sent to Recast #N · Alt+Shift+R shows it`. On a task row the same key sends the task's base request. The Issues footer shows `^R recast`.
- Acceptance: run `Reflected input: unencoded syntax characters` on `q` of `/search`; `Alt+Shift+S`, `Tab`, `Ctrl+R` → toast `✓ Sent to Recast #1 …`; `Alt+Shift+R` → request line `GET /search?q=hexeRfx7Ctx%3C%3E&sort=name&page=1`. Same result from the menu row. 2 keys.
- Bucket: fix now
- Files: `tools/scanner/mod.rs` (handle `SendToRecast` with the issue's primary transaction; hint), `menu.rs` only if the dedupe should check that the offered action is live
- Verified by: live run and code

### SCAN-02  Issue detail cannot be scrolled, never shows the evidence, and its request view shows the response
- Severity: major
- Screen: scans   Sizes: all (worst at 80x24: 6 visible lines)
- Evidence: `scans/120x40__issue-detail-scrolled-to-evidence.txt` (detail pane focused, after `PageDown` ×3, `Down` ×16, wheel down ×4, `Ctrl+End`): still `  1 HTTP/1.1 200 OK` … ` 12 <meta charset="utf-8">`, caret `Ln 1, Col 1 · 0/792 B`. The `.ansi` has no `match` background (`48;2;92;75;0`) cell: the reflected payload is in the body below line 12.
  `scans/120x40__issue-detail-view-prev.txt` after `Alt+Left`: title `─ Issue detail · request ─` over `  1 HTTP/1.1 200 OK` / `  2 Server: shopd/2.4`.
  Code: the pane's editor only ever gets `set_message` and `set_overlays` (`tools/scanner/mod.rs:962,1316`); no action is forwarded to it and the tool has no `focused_editor`. `load_detail` never scrolls to the span (`mod.rs:935-951`). `set_view` changes only `self.view` (`mod.rs:929-932`), while the loaded side follows the evidence span, not the view (`mod.rs:1310-1313`). The focused footer says `M-Right response` while the response is already shown (`DETAIL_HINTS`, `mod.rs:71-75`).
- Skill: Choose the Layout from the Work (selector plus detail: "keep the needed data in view"); Input, Focus, and Editing › Basic navigation.
- Change: selecting an issue shows the matched bytes on screen (the viewer opens scrolled to the evidence, highlighted). The focused detail pane scrolls with arrows, PgUp/PgDn and the wheel, and text can be selected and copied. `Alt+Left` shows the probe request with the payload highlighted; the title always names what is shown.
- Acceptance: issue 1 selected at 80x24: a row of the detail pane contains `hexeRfx7Ctx` with the match background. `Tab` to the pane, `Down` ×5: the caret is on line 6. `Alt+Left`: first line starts `GET /search?q=hexeRfx7Ctx`.
- Bucket: fix now
- Files: `tools/scanner/mod.rs`, `tools/scanner/render.rs`
- Verified by: live run and code

### SCAN-03  `t` opens Traffic with no row selected and nothing marks the evidence row
- Severity: major
- Screen: scans   Sizes: all
- Evidence: `scans/120x40__issue-t-traffic-no-row.txt`:
  ```
   Traffic  all · Scanner  / scan:q-lgfOsWbL5JtZ   6 of 26 │
     21 /search?q=hexeRfx7Ctx%3C%3E&sort…   792 ████  0 ms │
  …
   0/6 │ Intercept off     Enter open · ^G go to …
  ```
  and the exchange side says `No request selected / Select one in Logger`. Pressed from an issue whose pivot title was `request #21`. Code: `tools/scanner/mod.rs:811-816` sends only `ShowLoggerFilter("scan:<id>")`, the same for a task and an issue.
- Skill: app-patterns › Persistent Context ("stable identity"); owner's pivot rule.
- Change: from an issue, `t` lands on that issue's evidence row, selected and shown in the exchange pane. From a task it lands on the first probe. The filter chip reads `scan #1` (the task number the user knows), not an internal id.
- Acceptance: issue 3 selected, `t`: status row `3/6`, exchange pane shows `GET /search?q=hexeRfx7Ctx%27…`; then `Ctrl+R` sends it.
- Bucket: fix now
- Files: `tools/scanner/mod.rs`, `tools/logger/mod.rs` (accept a row to select with the filter), `app.rs` (`ShowLoggerFilter`)
- Verified by: live run and code

### SCAN-04  `x` deletes all finished scans and their issues at once, with no confirm, toast or undo
- Severity: major
- Screen: scans   Sizes: all
- Evidence: `scans/120x40__x-cleared-no-confirm.txt` after one `x` on a list of 3 tasks and 6 issues: ` Jobs  tools  scans · 0 tasks`, no toast in the status row. Code: `tools/scanner/mod.rs:546-551,913-926` (tasks and their issues dropped, engine told to clear). Issue rows are not kept elsewhere ("Issue rows are not kept after a restart", inventory). `x` means "clear filters" on eight other lists (CONV-08), and `Del` on the same list asks before cancelling a scan.
- Skill: Input, Focus, and Editing › Destructive action ("Show the exact target and consequence; choose confirmation proportional to reversibility").
- Change: `x` asks `Clear 3 finished scans? Their 6 issues go with them · probes stay in Traffic` with Cancel as default (CONV-02 key line), or clears and toasts `✓ Cleared 3 scans · 6 issues` with an undo. With nothing finished it toasts `No finished scans`.
- Acceptance: 3 finished tasks, `x`: the dialog names both counts; `Esc` keeps all rows.
- Bucket: fix now (confirm). The undo variant would be an owner decision.
- Files: `tools/scanner/mod.rs`
- Verified by: live run and code

### SCAN-05  All issues of one scan look the same in the list
- Severity: major
- Screen: scans   Sizes: all
- Evidence: `scans/120x40__data-issues.txt`: six rows ` low   90% Reflected input: unencoded syn… param.value`. They are six different probes (`<>`, `"`, `'`, `` ` ``, `\`, `{}`; rows 21–26 in `scans/120x40__issue-t-traffic-no-row.txt`). The only difference on screen is the one-line note under the detail pane (`payload · hexeRfx7Ctx<>`), drawn only for the selected row (`tools/scanner/render.rs:828-836`). The row prints the check name and the point context (`render.rs:760-790`), both constant within a task.
- Skill: Choose the Layout from the Work (browse related lists: rows must be tellable apart); Visual Hierarchy and Accessibility (meaningful labels).
- Change: an issue row shows what is specific to it: the payload (escaped, cut with `…`) and the transaction number, e.g. ` low  90%  #21  hexeRfx7Ctx<>   param.value q`. The check name moves to the pane title or the task row, where it already is.
- Acceptance: the six rows of the scan above differ in at least the payload column at 80x24.
- Bucket: fix now
- Files: `tools/scanner/render.rs`
- Verified by: capture and live run

### INSERT-01  A scan fired from insertion mode gives no feedback, then a stale `Scanning…` after it has finished
- Severity: major
- Screen: mode-insertion   Sizes: all
- Evidence: `mode-insertion/120x40__scan-fired-no-feedback.txt`, taken 0.4 s after `Enter` on a check: the last row is still ` INSERTION  2/9 param.value   Tab next · Enter checks · s repeat · m mark · Esc leave` (the mode bar owns the status row, so the toast from `app.rs:2815-2818` is not drawn). After `Esc`, more than 3 s later, the status row showed `Scanning… · Alt+Shift+S watches results` while both tasks were already `✓` (live). The only other cue is a first-time tip, `The scan is done. The navigation menu, then the bench: Ctrl+G.`, which appears the moment the scan starts.
- Skill: State and Async Work ("show its result before accepting a conflicting action"); Input, Focus, and Editing ("Keep essential instructions visible while a task is running").
- Change: firing a check in insertion mode shows `Scanning… #3` in the mode bar's right end (or the legend row), then `✓ #3 done · 6 issues · Alt+Shift+S shows them`. A toast that was never shown is not shown late.
- Acceptance: `F9`, `Tab`, `Enter`, `Enter`: within one frame the last two rows contain `Scanning`; when the task ends they contain its result; `Esc` afterwards shows no `Scanning…`.
- Bucket: fix now
- Files: `ui/status_bar.rs` (`render_insertion_bar`), `app.rs` (`fire_scan`, toast while a mode bar is up)
- Verified by: live run

### SCAN-06  No toast when a scan finishes or finds an issue
- Severity: major
- Screen: scans (seen from any screen)   Sizes: all
- Evidence: `tools/scanner/mod.rs:1298-1305`: `EngineNotice::Scan` toasts only for `Rejected`. Live: after `Scanning… · Alt+Shift+S watches results` nothing else appeared in 7 s (also journeys J2-g). The start toast lasts 4 s (`toast.rs:24-30`); a time-based check runs longer than that.
- Skill: State and Async Work; Input, Focus, and Editing ("Durable errors need a retrievable location" applies to results too).
- Change: when a scan ends the status row says `✓ Scan #2 done · 6 issues · Alt+Shift+S shows them`, or `Scan #2 done · no issues`, or the failure reason at warning level. Tied to the app-wide event log decision (GLOBAL-05) for the record.
- Acceptance: run a check from Traffic, stay in Traffic: a toast with the task number and issue count appears when the row turns `✓`.
- Bucket: fix now
- Files: `tools/scanner/mod.rs` (`on_engine`)
- Verified by: live run and code

### JOBS-01  The Jobs lens counts 0 while scan tasks exist
- Severity: major
- Screen: jobs, scans (Go menu and rail)   Sizes: all
- Evidence: `scans/120x40__go-menu-after-scan.txt`: `Jobs                  0` in the Lenses column next to `Bench  #1 Reflected input: unencoded syntax characters  ✓`. `scans/200x60__data-issues.txt` rail: `Jobs         0` with `scans · 2 tasks` on the context line. Code: `shell/app_quick.rs:155` and `shell/app_rail.rs:46` count `ToolId::Tools` only; the doc comment says "Jobs running jobs" (`app_rail.rs:34-36`). While the scan ran the count did not change either.
- Skill: app-patterns › Live Data ("an explicit distinction between unavailable and zero").
- Change: the Jobs count includes scans: running jobs plus running scans while anything runs, and it is not `0` while unseen finished scan results exist.
- Acceptance: one finished scan with issues, `Ctrl+G`: the Jobs row does not read `0`.
- Bucket: fix now
- Files: `shell/app_quick.rs`, `shell/app_rail.rs`
- Verified by: live run and code

### JOBS-02  After a scan, Go ▸ Jobs lands on the empty `tools` view
- Severity: major
- Screen: jobs   Sizes: all
- Evidence: `jobs/120x40__go-j-after-scan.txt` (`Ctrl+G`, `j` right after a scan with 6 issues): ` Jobs  tools  scans   0 jobs` and `No jobs in the example project`. `shell/lens.rs:329`: the lens always opens `JobsCmd::Show`. The switcher gives no count for `scans`, so nothing on this screen says results are one view away.
- Skill: Choose the Layout from the Work ("Back restores selection"); Responsive Behavior ("preserve state").
- Change and options (owner decision, it changes where a lens opens):
  - (a) the lens reopens on the view last used, and on `scans` when `tools` is empty and scan tasks exist;
  - (b) keep `tools` first but show counts in the switcher (`tools 0  scans 3`) and a line in the empty state: `3 scans under scans · Alt+Shift+S`;
  - (c) leave.
  Recommend (a) plus the switcher counts of (b).
- Acceptance: after a scan, `Ctrl+G`, `j` shows the task list, or the tools view names the scans and the key.
- Bucket: needs owner decision
- Files: `shell/lens.rs`, `shell/context_line.rs`, `tools/jobs/mod.rs`
- Verified by: live run and code

### SCAN-07  The task footer always leads with `Del cancel` and omits the task's real actions
- Severity: minor
- Screen: scans   Sizes: all
- Evidence: `scans/120x40__data-issues.txt` (finished task selected) and `scans/120x40__empty.txt` (no task at all): `Del cancel · ^G go to · F8 mode · x clear · …`. `Del` there only toasts `That scan has finished` (`dlg-scan-cancel/120x40__finished-task-delete`). `TASK_HINTS` is a fixed pair (`tools/scanner/mod.rs:63-66`). `r` rerun, `Shift+R`, `t` and `Enter` are in the menu and help only.
- Skill: Input, Focus, and Editing ("a short footer for currently available actions"); CONV-17.
- Change: footer by state. Running task: `Del cancel`. Finished task: `Enter issues · r rerun · t traffic · x clear`. Empty list: `F9` hint only, no `Del`, no `x`.
- Acceptance: finished task selected at 120x40: the last row has `r rerun` and no `Del cancel`.
- Bucket: fix now
- Files: `tools/scanner/mod.rs`
- Verified by: capture and live run

### SCAN-08  The Issues pane is not tied to the selected task, and the position counter shows the task while Issues has focus
- Severity: minor
- Screen: scans   Sizes: all
- Evidence: `scans/120x40__data-issues.txt`: task 1 selected (`Host header in… 0` issues) while the Issues pane lists the six issues of task 2 and highlights the first. `scans/120x40__issue-detail-evidence.txt`: Issues focused, status row `2/2` (the task's position; `tools/scanner/mod.rs:1489`). Nothing shows which of the six issues is selected except the row background (no `▸`, unlike the task list).
- Skill: Choose the Layout from the Work (persistent multi-panel: "Stable panel roles").
- Change: fix now part: with Issues focused the status row shows the issue position (`1/6`) and the issue cursor row has `▸` like the task list. Owner decision part: whether Issues lists only the selected task's issues.
  - (a) filter Issues by the selected task, title `Issues · #2 · 6`;
  - (b) keep all issues, add a `#task` column and keep the task cursor on the issue's task;
  - (c) leave.
  Recommend (a): it is the selector-plus-detail shape the rest of the screen already has.
- Acceptance: `Tab` to Issues, `Down`: status row `2/6`; the selected issue row starts with `▸`.
- Bucket: needs owner decision (list scope); the counter and cursor are fix now
- Files: `tools/scanner/mod.rs`, `tools/scanner/render.rs`
- Verified by: capture and live run

### SCAN-09  `Alt+I` on an issue says `Send to Ritual: not available yet` while the pivot menu offers Send to Ritual
- Severity: minor
- Screen: scans   Sizes: all
- Evidence: live, Issues focused, `Alt+I`: status row `Send to Ritual: not available yet` (the app's fallback at `app.rs:3871-3874`). The same row's pivot menu has `→ Send to Ritual` and it works (`scans-menu/120x40__issue-pivot-keyboard.txt`).
- Skill: Input, Focus, and Editing; CONV-17.
- Change: the Ritual and Comparer keys act on the issue's evidence request, the same way the pivot rows do.
- Acceptance: Issues focused, `Alt+I` → `✓ Sent to Ritual #1 …`.
- Bucket: fix now
- Files: `tools/scanner/mod.rs`
- Verified by: live run

### SCAN-10  At 80 columns the task table drops the Issues count
- Severity: minor
- Screen: scans   Sizes: 80x24
- Evidence: `scans/80x24__data-issues.txt`: header `  #     Check           Requests  │`; rows `    2 ✓ Reflected inpu… 6/12      │`. The `Issues` column (`6 LOW`) and `Point` are gone; the check name is cut to 14 cells in a 34-cell pane. At 120 the row has `param.value q     6/12      6 LOW`. Table: `tools/scanner/render.rs:404-520`.
- Skill: Responsive Behavior ("Use constraints and content priorities").
- Change: at 80 columns the row keeps the issue count (the result) and gives up `Requests` first: `  2 ✓ Reflected inpu…  6 LOW`.
- Acceptance: 80x24 capture of the same state contains `6 LOW` in the task row.
- Bucket: fix now
- Files: `tools/scanner/render.rs`
- Verified by: capture

### SCAN-11  Scans and Jobs menus: the pivot block is scrolled away and the title names a request
- Severity: minor
- Screen: scans-menu   Sizes: all
- Evidence: `scans-menu/120x40__task-menu.txt`: `┏ Pivot · request #6 ━━━━━━━ ▴ 6 above ┓` then `Enrich / this host also has 9000 tcp open` above the task rows; the menu was opened on scan task 2. `scans-menu/120x40__issue-menu.txt`: `Pivot · request #25` on an issue. The Enrich line says the host "also has" the port the request went to.
- Skill: Visual Hierarchy and Accessibility (meaningful labels); CONV-20 (local fix).
- Change: title `Scan #2 · Reflected input…` or `Issue · #25`; the tool's own rows are visible without scrolling; the menu opens at its top (pivot `Send` rows first), not at `▴ 6 above`.
- Acceptance: right click a task row at 80x24: the title starts `Scan #`, and no `▴ N above` is shown on open.
- Bucket: fix now
- Files: `tools/scanner/mod.rs` (`context_menu`, `graph_node`), `menu.rs`
- Verified by: capture and live run

### SCAN-12  Rerun form: most of its keys are shown nowhere
- Severity: minor
- Screen: dlg-scan-rerun   Sizes: all
- Evidence: `dlg-scan-rerun/80x24__form.txt` last row: ` Rerun scan │ Intercept off   Tab next field · Enter run · Esc cancel`; the box has no key line. Hard-coded in `tools/scanner/form.rs:742-831`: `Space` opens a picker, `←/→` cycle or adjust, `↑/↓` move (with Shift ×10), digits type the cap, on Calibrate a digit sets the sample count; none is on screen. The `▾` after a value is the only hint that `Space` does something. The picker's own keys (`Home/End`, first letter) are also unlisted. `Enter` is labelled `run` whichever control has focus. `j/k` do nothing (CONV-21).
- Skill: Input, Focus, and Editing ("contextual help view"; "footer for currently available actions"); CONV-24 (key line directly above the buttons).
- Change: a key line above the buttons that follows the focused field: dropdown `Space list · ←/→ change`; number `type or ←/→ · Shift+↑/↓ ±10`; toggle `Space toggles`; button `Enter <label>`.
- Acceptance: `R`, focus on Check: the box contains `Space list`; `Tab` to Max requests: it contains `←/→`.
- Bucket: fix now
- Files: `tools/scanner/form_render.rs`, `tools/scanner/mod.rs` (`FORM_HINTS`)
- Verified by: capture and code

### SCAN-13  Rerun form at 80x24 covers the task it reruns and the card it compares with
- Severity: minor
- Screen: dlg-scan-rerun   Sizes: 80x24
- Evidence: `dlg-scan-rerun/80x24__form.txt`: the box starts on the selected row (`▸   2 ✓ R┏ Rerun scan ━━`) and covers `Ran · #2` down to `Check`; the context column of the issues shows as `alue`. It is not clipped (62 of 80 columns), but nothing of the original run's Point or Check stays readable, and the line `Changed fields are marked` depends on a mark that is not there until a field changes.
- Skill: Responsive Behavior ("Keep the selected item visible while collapsing secondary panels").
- Change: at short heights the form sits in the lower pane's place (it replaces the `Ran` card it duplicates) so the task row stays visible.
- Acceptance: 80x24, `R`: the row `▸   2 ✓ Reflected inpu…` is fully visible above the form.
- Bucket: fix now
- Files: `tools/scanner/form_render.rs`
- Verified by: capture

### SCAN-14  Cancel-scan dialog: title cut without a mark, body line cut, two buttons that both say Cancel
- Severity: minor
- Screen: dlg-scan-cancel   Sizes: all (same 58-cell box at 200x60)
- Evidence: `dlg-scan-cancel/80x24__running-confirm.txt`:
  ```
  ┏ Cancel scan “Reflected input: unencoded syntax characte┓
  ┃It stops where it is; probes already sent stay in histo…┃
  ┃              [ Cancel scan ]   [ Cancel ]              ┃
  ```
  Built at `tools/scanner/mod.rs:877-888`. The closing quote and `?` of the title are lost.
- Skill: Input, Focus, and Editing › Destructive action ("exact target and consequence"); CONV-02 and CONV-04 (local fix).
- Change: title `Cancel scan #3?`, the check name on the first body line (wrapped or ellipsized), the consequence line wrapped, buttons `[ Cancel scan ]  [ Keep scanning ]`.
- Acceptance: `Del` on a running task at 80x24: the title ends in `?`, no body line ends at the border without `…`, the second button is not `Cancel`.
- Bucket: fix now
- Files: `tools/scanner/mod.rs`, `dialog.rs` (title ellipsis, body wrap)
- Verified by: capture

### SCAN-15  The issue detail leaves out what the check knows
- Severity: minor
- Screen: scans   Sizes: all
- Evidence: `scans/120x40__issue-detail-evidence.txt`: the pane is the raw response plus one note row, ` payload · hexeRfx7Ctx"`. The note is `verify` or `payload`, never both (`tools/scanner/render.rs:828-836`). The check's description, remediation and references (carried on the issue per CLAUDE.md "Scanner check framework extensions") appear nowhere on this screen, and the probe request is not reachable (SCAN-02). `Enter` on an issue is labelled `Enter detail` and changes nothing visible, because selecting the row already loaded it (`mod.rs:833-835,538`).
- Skill: Choose the Layout from the Work (selector, details, explicit action state).
- Change: the detail pane has a short head above the message: check name, point and payload, confidence, the `verify` line, and one line of description. `Enter` on an issue moves focus into the detail pane (so `Enter detail` is true).
- Acceptance: issue selected at 120x40: the detail pane shows both `payload ·` and the check's verify or description text; `Enter` gives `━ ▸ Issue detail`.
- Bucket: needs owner decision (it changes the pane's layout): (a) head rows inside the detail pane; (b) a third view `info` beside request/response; (c) leave and rely on the finding. Recommend (a).
- Files: `tools/scanner/render.rs`, `tools/scanner/mod.rs`
- Verified by: capture, live run, code

### INSERT-02  Marks can be set but nothing uses them; the legend says so and is cut
- Severity: minor
- Screen: mode-insertion   Sizes: all
- Evidence: `mode-insertion/120x40__marked-two.txt`: `     param.value  sort=name   3/9  2 marked (no scan-all yet│` (the closing bracket is cut at the pane edge, no `…`). `tools/insertion/mod.rs:221-229`. The mode bar still offers `m mark`; `x` clears marks and is not in the bar.
- Skill: Input, Focus, and Editing (footer for available actions); Anti-pattern in the brief's terms: "an action the screen offers that does nothing".
- Options (owner decision, it removes or adds a feature):
  - (a) take `m mark` out of the mode bar and the legend until the multi-point scan exists (keys stay bound);
  - (b) make marks useful now: with marks set, `Enter` on a check runs it on every marked point (one task each);
  - (c) leave.
  Recommend (b) if cheap, else (a). In all cases the legend text fits or ends in `…`.
- Acceptance: for (a): the mode bar has no `m mark`. For (b): two marks, `Enter`, pick a check → two tasks in scans.
- Bucket: needs owner decision
- Files: `tools/insertion/mod.rs`, `ui/status_bar.rs`, `app.rs`
- Verified by: capture

### INSERT-03  At 80 columns `F9` from the list only says `focus one`; inside the exchange the legend floats mid-pane
- Severity: minor
- Screen: mode-insertion   Sizes: 80x24
- Evidence: live at 80x24 on a Traffic row: `F9` → `Insertion points apply to a request · focus one` (`app.rs:2636`); the request is not on screen under 100 columns and the toast does not name `Enter`. After `Enter`, `F9`: `mode-insertion/80x24__after-enter-f9.txt` shows the legend `     path.segment  path[0]=search   1/9 │` three rows above the pane's bottom with blank rows under it, and the mode chip cut to `INSERTION  1/9 path.s…`. capG's `80x24__data-param-value.txt` has no legend row at all. Legend placement: `ui/mod.rs:311-322` (the editor's status row, else its last text row).
- Skill: Responsive Behavior; Input, Focus, and Editing (discoverable next step).
- Change: `F9` on a list row opens the row's request and enters insertion mode in one step (or the toast reads `… · Enter opens the request, then F9`). The legend is always the last row of the request pane. At 80 columns the mode chip drops the taxonomy (the legend has it) instead of cutting it.
- Acceptance: 80x24, Traffic row 6, `F9`: the mode bar reads `INSERTION 1/9`, and row 23 starts with ` path.segment`.
- Bucket: fix now
- Files: `app.rs` (insertion toggle), `ui/mod.rs`, `ui/status_bar.rs`
- Verified by: live run and capture

### INSERT-04  A marked point is bold only, and the legend does not say the hot point is marked
- Severity: minor
- Screen: mode-insertion   Sizes: all
- Evidence: `mode-insertion/120x40__marked-two.ansi` row 3: marked `hexe` is `1;4` + `38;2;77;46;18` (bold, underlined, the 1.45:1 colour of GLOBAL-02); unmarked `search` is `4` + the same colour; hot and marked `name` is bold on the filled background. `theme/mod.rs:288-303`. In the `.txt` capture the three states are identical. Bold on a low-contrast colour is the whole "marked" signal; the legend only gives a total (`2 marked`).
- Skill: Visual Hierarchy and Accessibility ("Pair status colors with text or shape"). Not a re-report of GLOBAL-02: this is the marked state, which stays weak after the colour is fixed.
- Change: the legend says `· marked` when the hot point is marked, and `m` in the mode bar reads `m unmark` there. A marked point carries a shape cue (for example the `+` Mark rows already uses, in the gutter of its line).
- Acceptance: NO_COLOR, `F9`, `Tab`, `m`: the legend row contains `marked` for that point and not after `Tab`.
- Bucket: fix now
- Files: `tools/insertion/mod.rs`, `ui/status_bar.rs`
- Verified by: capture (`.ansi`) and code; NO_COLOR path code only

### INSERT-05  Checks menu: every row starts `Quick scan for`, names are cut although the screen has room, severities are one colour
- Severity: minor
- Screen: menu-insertion-checks   Sizes: all
- Evidence: `menu-insertion-checks/200x60__menu-open-param-value.txt`: a 56-cell menu on a 200-column screen with `Quick scan for Open redirect to a tester-chos…  med`, `Quick scan for Database error text after an u…  med`. Label built at `tools/insertion/mod.rs:277`, cut by `fit_label` (`:322-330`); the tag is always `danger` (`:281`, CONV-15). Three rows differ only after the cut (`… error text after an u…`, `… error text aft…`, `… error text after an…`). No type-to-filter; a letter jumps to the first row starting with it, and every row starts with `Q`.
- Skill: Visual Hierarchy and Accessibility (meaningful labels); CONV-15 (local fix).
- Change: rows are the check names alone (the title already says these are checks for this point), as wide as the screen allows, with the severity in its spec colour. Letter jump then works on the check name.
- Acceptance: 120x40, `F9`, `Tab`, `Enter`: no row contains `Quick scan for`; `Database error text after an unbalanced quote` (or the full name) is not cut; `high` is red, `med` amber, `low` blue, `info` muted in the `.ansi`.
- Bucket: fix now
- Files: `tools/insertion/mod.rs`, `menu.rs` (tag colour)
- Verified by: capture and code

### JOBS-03  New-job form opens on Target, so the arrows never reach the tool chips
- Severity: minor
- Screen: dlg-jobs-new   Sizes: all
- Evidence: live in `a12-b`: `n`, `Right`, `Down` leave `Tool  nmap  ffuf  subfinder` unchanged; typing `127.0.0.1`, `Left` ×2, `X` gives `Target    127.0.0X.1` (arrows edit the text). Only `Shift+Tab` (or `Tab`, which wraps) reaches the chips; then `Right` picks ffuf (`dlg-jobs-new/120x40__tool-focused.txt`). The key line says `Enter shows the command · Tab next field · Esc cancels` and does not mention how to choose the tool. `tools/jobs/form.rs:188-246` (`Tool` focus handles `←/↑/→/↓/Space`; initial focus Target, `:266`).
- Skill: Input, Focus, and Editing › Text fields; Basic navigation ("discoverable focus movement").
- Change: `↑` from Target moves to the Tool row and `↓` from Tool back to Target (fields are stacked, so this is the direction a user tries). The key line reads `↑ tool · Tab next field · Enter shows the command · Esc cancels`.
- Acceptance: `n`, `Up`, `Right`: the selected chip is `ffuf` and the Wordlist field appears.
- Bucket: fix now
- Files: `tools/jobs/form.rs`, `tools/jobs/render.rs`
- Verified by: live run and code

### JOBS-04  The command review is drawn on top of the still-visible form, and one `Esc` closes both
- Severity: minor
- Screen: dlg-jobs-new   Sizes: all
- Evidence: `dlg-jobs-new/80x24__review-stacked.txt`:
  ```
      ┏ Run a┏ Run nmap? ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓━━━━━━┓
      ┃  Tool┃  nmap -sV -T4 --top-ports 1000 -oX - 127.0.0.1         ┃      ┃
      ┃  Targ┃  Not in scope: 127.0.0.1 · runs only if you confirm    ┃      ┃
  ```
  Live: `Esc` on `Run nmap?` removed the form as well (back to the bare Jobs list), so correcting a typo in the target means `n` again. The key line is `Tab then Enter runs it · Esc cancels` (CONV-02 minority form).
- Skill: Input, Focus, and Editing › Modal dialog ("restore the prior valid focus target when it closes"); CONV-24 and CONV-06 (local fix).
- Change: the review replaces the form (one box). `Esc` returns to the form with the typed values and focus on Target. Key line in the majority form.
- Acceptance: `n`, type a target, `Enter`: only one box border is on screen. `Esc`: `Run a tool` is back with the target text.
- Bucket: fix now
- Files: `tools/jobs/mod.rs`, `tools/jobs/render.rs`
- Verified by: live run

### JOBS-05  The form and the review offer a tool that is not installed
- Severity: minor
- Screen: dlg-jobs-new   Sizes: all
- Evidence: on this machine `which nmap ffuf subfinder` finds nothing. `dlg-jobs-new/120x40__tool-focused.txt` (4 s after opening): `Tool      nmap   ffuf   subfinder`, no `✗`. `dlg-jobs-new/120x40__review-stacked-a12.txt`: `Run nmap?` with `[ Run ]`. capG saw `nmap ✗ ffuf ✗ subfinder ✗` and `nmap is not installed (not found on PATH)` in an earlier run, so the mark depends on a probe that had not answered. Chip text: `tools/jobs/render.rs:1328-1334`.
- Skill: State and Async Work (loading is a state: "an explicit distinction between unavailable and zero").
- Change: until the probe answers, the hint line says `Checking for nmap…`; a missing tool always shows `✗` and `[ Review ]` says why it cannot run before the review opens.
- Acceptance: with no nmap on PATH, `n`: within the first frame the form shows either `Checking…` or `nmap ✗`; `Enter` does not open `Run nmap?`.
- Bucket: fix now
- Files: `tools/jobs/form.rs`, `tools/jobs/render.rs`, `tools/jobs/mod.rs`
- Verified by: live run (I did not press Run)

### JOBS-06  In the example project the footer and the pane badge offer `n run`, which only refuses
- Severity: minor
- Screen: jobs   Sizes: all
- Evidence: `jobs/80x24__empty-example.txt` last row ` 0/0 │ Intercept off       n run · ^G go to · …` and `+ Run a tool` on the pane border; `jobs/120x40__new-refused-example.txt`: `External tools are unavailable in the example project`. The empty state already says so.
- Skill: Input, Focus, and Editing ("footer for currently available actions"); CONV-17 (local fix).
- Change: in the example project the footer has no `n run` and the badge is drawn disabled; the refusal toast stays for the key.
- Acceptance: `--example`, `Ctrl+G`, `j`: the last row has no `n run`.
- Bucket: fix now
- Files: `tools/jobs/mod.rs`, `tools/jobs/render.rs`
- Verified by: capture

### INSERT-06  `s repeat` with nothing to repeat opens the checks menu without saying so
- Severity: polish
- Screen: mode-insertion   Sizes: all
- Evidence: `mode-insertion/120x40__s-repeat-fired-no-feedback.txt` (first `s` after entering the mode): status row ` Traffic › Menu │ … Enter run · Esc close`; the bar had said `s repeat`.
- Skill: Input, Focus, and Editing (footer hints true in this state).
- Change: the bar shows `s repeat <check name>` once there is a last check, and no `s` hint before.
- Acceptance: fresh `F9`: no `s repeat` in the bar; after one scan: `s repeat Reflected…`.
- Bucket: fix now
- Files: `ui/status_bar.rs`, `app.rs`
- Verified by: live run

### SCAN-16  Severity and title formats differ from the baseline
- Severity: polish
- Screen: scans   Sizes: all
- Evidence: `scans/120x40__data-issues.ansi` row 4: `low   90%` in plain text colour, the issue name in accent (`38;2;255;140;66`); the task row says `6 LOW`; the card says `· low`. Pane title `Issues (6)` (`tools/scanner/render.rs:683`), context line `scans · 2 tasks` inline, `stopped after 2 request(s)` in the cancelled card.
- Skill: Visual Hierarchy and Accessibility (semantic slots); CONV-15, CONV-12 (local fix).
- Change: one severity spelling and the spec colours; `Issues · 6`; `2 tasks` right-aligned; a real plural.
- Acceptance: `.ansi` of the issue list: `Low` in the `info` colour; title `Issues · 6`.
- Bucket: fix now
- Files: `tools/scanner/render.rs`, `tools/scanner/mod.rs`
- Verified by: capture

### SCAN-17  The empty state names only `F9`
- Severity: polish
- Screen: scans   Sizes: all
- Evidence: `scans/120x40__empty.txt`: `No scans yet / Reveal points: F9 / then pick a check`. `F9` pressed on this screen answers `Insertion points apply to a request · focus one`. Quick Cast (Space ▸ `z`) is the other way in and is not named.
- Skill: empty states say what to press next (brief); CONV-10.
- Change: `No scans yet / Open a request in Traffic or Recast, then F9 shows its insertion points / or select text and use Quick Cast`.
- Acceptance: the empty state names where to press `F9`.
- Bucket: fix now
- Files: `tools/scanner/mod.rs:87-93`
- Verified by: capture and live run

### JOBS-07  Jobs menu ticks `Show job output` with no job selected
- Severity: polish
- Screen: jobs-menu   Sizes: all
- Evidence: `jobs-menu/120x40__menu-open-example.txt`: `┃  ✓ Show job output    no job selected ┃` next to `┃    Show job results   no job selected ┃`. A row that is both on and unavailable.
- Skill: Visual Hierarchy and Accessibility (status paired with text).
- Change: the two view rows carry no tick while no job is selected.
- Acceptance: right click the empty list: no `✓` on a row whose right column is `no job selected`.
- Bucket: fix now
- Files: `tools/jobs/mod.rs:1338`
- Verified by: capture

### JOBS-08  While the new-job form is open the status row says nothing about it
- Severity: polish
- Screen: dlg-jobs-new   Sizes: all
- Evidence: `dlg-jobs-new/120x40__first-open.txt` last row: ` 0/0 │ Intercept off │ ◆ temporary` (list position, no title, no hints), while the review shows ` Jobs › Run nmap?` and the rerun form shows ` Rerun scan │ … Tab next field · Enter run · Esc cancel`. `HINT_FORM` exists (`tools/jobs/mod.rs:112-115,1564`) but is not drawn. The form's key line is left-aligned above a blank row and the buttons.
- Skill: Input, Focus, and Editing › Modal dialog; CONV-24 (local fix).
- Change: status row `Jobs › Run a tool`; key line directly above the buttons.
- Acceptance: `n`: last row starts ` Jobs › Run a tool`.
- Bucket: fix now
- Files: `tools/jobs/mod.rs`, `tools/jobs/render.rs`
- Verified by: capture and live run

### JOBS-09  Browser strip and dialog: a classic name, a cut line, a silent dead end
- Severity: polish
- Screen: jobs-browser   Sizes: 120x40 (strip at all three)
- Evidence: `jobs-browser/120x40__no-display.txt`: toast `! HEXE's browser cannot start · see Tools` (the screen is called Jobs: CONV-11 wording, local here). `jobs-browser/120x40__reset-profile-dialog.txt`: `┃Its cookies, logins and history for this project are de…┃` (CONV-04). The strip's reason `No display (DISPLAY and WAYLAND_DISPLAY unset) · run HEXE in a graphical session` stays for the session with no way to dismiss it. Browser actions have no chord and no menu row on this screen (palette only).
- Skill: Visual Hierarchy and Accessibility (meaningful labels); CONV-04.
- Change: toast `… · see Jobs`; the dialog wraps its body; the Jobs menu gets `Open HEXE's browser…` (with the reason when it cannot start).
- Acceptance: palette `Open HEXE's browser` without a display: the toast ends `see Jobs`; the reset dialog has no line ending in `…`.
- Bucket: fix now
- Files: `tools/jobs/browser.rs`, `tools/jobs/mod.rs`
- Verified by: capture

### INSERT-07  The legend is cut at the request pane's edge although the row is free
- Severity: polish
- Screen: mode-insertion   Sizes: 80x24, 120x40
- Evidence: `mode-insertion/120x40__marked-two.txt` (see INSERT-02): the legend is clipped to the request pane's 60 cells (`ui/mod.rs:311-331`), no `…`. With a long header value (`fit_value(…, 24)`, `tools/insertion/mod.rs:219`) plus a mark count it cannot fit at 80x24 (40-cell pane). GLOBAL-14 covers the unescaped bidi path in the same function.
- Skill: Terminal Capability Policy (truncate at boundaries, mark the cut); CONV-04.
- Change: the legend gives way in order (mark count, then value) and ends in `…` when cut.
- Acceptance: 80x24, two marks: the legend row has no half word at the divider.
- Bucket: fix now
- Files: `tools/insertion/mod.rs`, `ui/mod.rs`
- Verified by: capture

## Pivot path from this group (steps to a ready-to-send request)

| From | Path the screen offers | Result | Working path today |
|---|---|---|---|
| scan issue | `Ctrl+R`, or menu `Send to Recast` | `Nothing to send` (SCAN-01) | `t`, pick the row by eye, `Ctrl+R`, `Alt+Shift+R`: 4 keys and a guess (SCAN-03) |
| scan issue | `.` → `→ Send to Ritual` | works, 2 keys | |
| scan task | `.` pivot | no Recast row for the same reason only if the task menu offered it; the task menu does not, so `→ Send to Recast` is in the scrolled-away block (SCAN-11) | `t`, `Home`, `Ctrl+R` |
| insertion point | `Enter`, pick check | scan runs; no feedback (INSERT-01) | `Alt+Shift+S` after guessing it is done |
| job row | not reachable in the audit (no tool installed) | | |

No copy-paste is needed anywhere once SCAN-01 and SCAN-03 are fixed.

## Witch names

Nothing on these screens uses a witch name except `Send to Recast` / `Ritual` rows and the toast `Alt+Shift+R goes to Recast`. `Quick scan for …` and `Scan tasks` are plain. The Jobs tour box says `Scans are under Jobs › scans`, which is clear.

## Hostile content

- Scans against the hostile origin produced no issue (capG), so issue rows and the payload note were not seen with hostile bytes. The detail viewer is the shared editor (escape model). The payload note and legend go through `fit_value`-style code: GLOBAL-14.
- Jobs: labels and targets are escaped (`escaped_text`, `tools/jobs/render.rs:1330`, `mod.rs:1099`). Not seen live.
- No OSC in any `.ansi` of this group's folders.

## Mouse and keyboard parity

- Key only: `r`, `Shift+R`, `t`, `x`, `Del` have menu rows (right click) but no on-screen click target. The `Ran` card's `Request #6 GET /search…` line is not clickable (it names the base row).
- Mouse only: none found. Insertion points are clickable and have `Tab`/`Enter`.
- The detail pane has neither (SCAN-02).

## Noticed, left alone

- Tip strip after the first scan: `The scan is done. The navigation menu, then the bench: Ctrl+G.` appears when the scan starts and is hard to parse (`mode-insertion/120x40__after-scan-tip.txt`). Tips group.
- The Tour box for the bench covers the insertion legend (`mode-insertion/120x40__scan-fired-no-feedback.txt`), and `Tour · Jobs` covers the switcher (`jobs/120x40__go-j-after-scan.txt`). CONV-18.
- Traffic empty exchange text `Select one in Logger` / `Select one in HTTP history` under the lens (`scans/120x40__issue-t-traffic-no-row.txt`). CONV-10/11.
- A finding made from a scan issue has empty Description and Remediation (journeys J2-d). Group 13.
- Enrich pivot `this host also has 9013 tcp open` on a request to that very port. Pivot menu group.
- Help overlay prints the full state path of the project (`scans/120x40__help-here.txt`). Conventions §5.
- The Space menu's `z cast a check…` and the checks menu are two routes to the same list with different row text (`Quick Cast · param.value` vs `Quick scan for`). Group of the Space menu.

## Could not verify

- Jobs table with rows, Output/Results panes, cancel-job and run-again dialogs: no external tool is installed and none may be run.
- Browser plan confirm and refused-hosts menu: no display.
- `No checks match` row, `Inconclusive`, `Not applicable`, `Interrupted` cards.
- NO_COLOR rendering of insertion states and of the issue cursor: read from `theme/mod.rs:288-303` and conventions §1.2, not captured.
- `F9` from a focused list row at 120 columns (where the request pane is visible beside the list): only tried at 80.
- What `[ Run ]` does for a tool that is not on PATH (not pressed).
- Kitty-only chords (`Ctrl+Shift+S`, `Ctrl+Shift+.`): Alt fallbacks used.

## Extra captures taken

- `scans/120x40__go-menu-after-scan`, `scans/120x40__issue-t-traffic-no-row`, `scans/120x40__issue-detail-view-prev`, `scans/120x40__issue-detail-scrolled-to-evidence` (name states the attempt: the pane did not scroll), `scans/120x40__help-here`, `scans/120x40__x-cleared-no-confirm`
- `scans-menu/120x40__issue-pivot-keyboard`, `scans-menu/120x40__issue-send-to-recast-nothing`
- `jobs/120x40__go-j-after-scan`
- `dlg-jobs-new/120x40__tool-focused`, `dlg-jobs-new/120x40__review-stacked-a12`, `dlg-jobs-new/80x24__review-stacked`
- `mode-insertion/80x24__after-enter-f9`, `mode-insertion/120x40__scan-fired-no-feedback`, `mode-insertion/120x40__s-repeat-fired-no-feedback` (shows the menu `s` opened)
