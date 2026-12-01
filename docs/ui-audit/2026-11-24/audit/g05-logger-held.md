# Group 5 audit: Logger and Held (`traffic-all`, `dlg-logger-clear`, `held`, `held-menu`)

Auditor tag `a05`. Binary `hexe-before`, lens shell. Standard: hyperskills TUI design skill. Paths are relative to
`crates/hexe-tui/src/` unless they start with `captures/` (= `captures/before/`) or `hexe-core/`. Live runs: `a05-ex`
(example project, proxy 43383, shop 9008) and `a05-st` (`--temp` with port 8080 already taken); both stopped.

## Summary

- No blocker. 19 findings: 4 major (all Held), 12 minor, 3 polish; 14 fix now, 5 need an owner decision. Ordered by severity within each prefix (HELD first, then LOGGER).
- Held states its state well in the normal case (toolbar, title `request 1 of 3 · edited`, status row `Intercept on · 3 pending` in bold amber), but three things let a user damage or lose a held request without noticing: the first key after a request parks is typed into it (tour box, CONV-18), `Enter` on arrival puts a blank line above the request line, and `Ctrl+T` (a global key) releases the whole queue with no message.
- With the proxy not running, Held still says `Intercept is on · Waiting for requests to 127.0.0.1:8080`. In the example project the address shown **is** the live one; the reported "configured, not live" address only appears when the listener failed to start.
- The Logger's follow behaviour meets the skill's log-viewer invariant (scrolling back stops the follow, `N new ↓` counts, pause shows `paused · N left out`). Its gaps are in hints, the cleared state's mouse-only instruction, the clear dialog's wording and chips that vanish with width.
- No control sequence from a hostile request or response reached the terminal in any Held or Logger capture.

## Works well, leave alone

- Logger follow: with the wheel scrolled back the viewport stays put while rows arrive and the context line shows `6 new ↓` with the total (`99/105`); with the selection on the last row the tail is followed (checked live).
- Logger pause: chip `paused · 5 left out` in bold amber on the context line, footer switches to `p resume`, nothing is lost (`Show cleared and paused requests` brings rows back). `captures/traffic-all/120x40__a05-paused-5-left-out`.
- Source chips: an active chip is bold reverse, so it survives NO_COLOR; `clear` and `N of M` appear with it (`traffic-all/120x40__chip-recast-off.ansi`).
- Held title and markers: `Intercept · request 2 of 3 · edited`, `•` on the edited row of Pending, edits kept when another pending row is selected, `Ctrl+Z` restores.
- Held status row: `Intercept on · 3 pending` bold amber on every screen; toasts name the exact message (`Dropped GET 127.0.0.1:9008/search?q=parked2`, `Forwarded edited GET …`).
- Held info line `→ GET <url> · from <client> · <time>` and `← 302 for GET …` for responses; the URL is cut first so the tail stays.
- Held toolbar buttons carry the id or queue generation they were drawn for (`tools/proxy/intercept_render.rs:105-138`): a late click cannot hit another message. Disabled buttons have no click target.
- Held context menu on an empty queue: every row disabled with its reason (`nothing intercepted`).
- Dropped requests are kept in the log as `DRP`.
- Hostile parked request: escaped path, tab as `»`, a 400-character header wraps inside the pane, Pending row cut with `…` (`held/*__hostile-parked`).
- Pivot path: from a Logger row or a held request, `Ctrl+R` gives a ready-to-send Recast tab in one step; `.` and the row menu lead with the pivot section.

## Findings

### HELD-01  With the proxy stopped, Held says it is waiting for requests on an address nobody is listening on
- Severity: major
- Screen: held   Sizes: all (seen at 120x40)
- Evidence: `captures/before/held/120x40__a05-proxy-stopped-intercept-on.txt`:
  ```
   Held  proxy 127.0.0.1:8080                                                  0 pending
                                Intercept is on
                    Waiting for requests to 127.0.0.1:8080
   Requests now wait in Held until you forward them.
   Held │ Proxy stopped · Intercept on                  ✗ Proxy not started: port in use
  ```
  `tools/proxy/intercept.rs:149-165` (empty lines use `{proxy.listener}`), `tools/proxy/render.rs:94` (context line), `app.rs:196-203` (the listener string is the configured address until the engine reports a bound one). Port 8080 belonged to another process. `conventions.md` §7 says the example project's Held line shows `:8080`; that did not reproduce: the example shows the live port (43383 on screen = `hx.sh ports`).
- Skill: Choose the Layout from the Work (explicit action state); app-patterns › Live Data ("distinction between unavailable and zero"); CONV-10.
- Change: when the listener is not running, Held's pane reads `Proxy is not running` with the reason and the next step, the context line shows `proxy stopped`, and neither the tip nor the pane claims requests will wait.
- Acceptance: `hx.sh start x 120 40 --temp` with 8080 taken, `Esc`, `Alt+Shift+I`, `Ctrl+T`: no line contains `Waiting for requests to`; the pane names the failure and a key or place to fix it.
- Bucket: fix now
- Files: `tools/proxy/intercept.rs`, `tools/proxy/render.rs` (group 4), tip trigger in `tutorial/app_live.rs` (group 17)
- Verified by: live run

### HELD-02  The key that dismisses the Held tour box is typed into the held request
- Severity: major
- Screen: held   Sizes: all (seen at 120x40)
- Evidence: `captures/before/held/120x40__a05-tour-key-typed-into-held.txt` (pressed `x` on the first parked request):
  ```
  ━ ▸ Intercept · request 1 of 3 · edited ━━━
    1 xGET /search?q=parked1 HTTP/1.1
  ```
  The box (`Tour · Held … any key carries on`) also covers the Pending list at the moment the first requests arrive (`held/120x40__focus-next-pane.txt`). `Ctrl+F` would then send `xGET`.
- Skill: Input, Focus, and Editing › Text fields; Anti-Patterns › Global mnemonic shortcuts consume text input (CONV-18, owner decision).
- Change: closing the tour box never changes the held message.
- Acceptance: first visit, park a request, press `x`: the box closes, the title has no `· edited`, line 1 is `GET …`.
- Bucket: needs owner decision. Options: (a) CONV-18 (a): the Tour box swallows its dismissing key; (b) the Held tour is shown when Held is first opened with an empty queue, never over a parked message; (c) both. Recommend (c).
- Files: `ui/live.rs`, `tutorial/app_live.rs`, `assets/tutorial/tours.toml` (group 17)
- Verified by: live run

### HELD-03  `Ctrl+T` releases every held request without saying so
- Severity: major
- Screen: held (and any screen, the key is global)   Sizes: all
- Evidence: live, 2 parked, `Ctrl+T`: screen went straight to `Intercept is off / Ctrl+T turns it on`, status row showed hints, no toast; both clients then got `200`. `tools/proxy/intercept.rs:1124-1142`: a toast is sent only when edited items were sent (`sent > 0`) or emptied. The empty state, the tour and the toolbar button `[ Intercept is on ]` do not say that turning it off forwards the queue.
- Skill: Input, Focus, and Editing › Destructive action ("show the exact target and consequence"); State and Async Work (operation state explicit).
- Change: turning intercept off with N held shows `Intercept off · N held requests forwarded`; the on-state text says what `Ctrl+T` will do to the queue.
- Acceptance: park 2, `Ctrl+T`: the status row shows a toast with `2` and `forwarded`. With 0 held: no such count.
- Bucket: fix now (the message). Whether a non-empty queue should ask first is the owner's call; I would not add a confirm.
- Files: `tools/proxy/intercept.rs`
- Verified by: live run

### HELD-04  `Enter` on a newly parked request puts a blank line above the request line
- Severity: major
- Screen: held   Sizes: all
- Evidence: `captures/before/held/120x40__enter-pressed.txt`:
  ```
  ━ ▸ Intercept · request 1 of 3 · edited ━━━
    1
    2 GET /search?q=parked&sort=name HTTP/1.1
  ```
  Reproduced live. Focus lands in the editor with the caret at 1:1; in the Pending list the footer says `Enter edit` and `Enter` moves focus to the editor, so a second `Enter` does this. On every other list `Enter` opens.
- Skill: Input, Focus, and Editing › Basic navigation; Destructive action (the edit is sent on `Ctrl+F`).
- Change: the owner decides what `Enter` means on a held message; the screen should make it hard to forward an accidental edit.
- Acceptance: depends on the option.
- Bucket: needs owner decision. Options: (a) keep the editor focused, but place the caret at the end of the request line and show `· edited` in amber so the change is noticed; (b) focus the Pending list on arrival (`Enter edit` then enters the editor on purpose); (c) keep as is and add `^Z undo` to the footer while a held message is edited. Recommend (b) plus the footer hint of (c).
- Files: `tools/proxy/intercept.rs`
- Verified by: live run

### HELD-05  At 80 columns the footer of a parked request offers Forward only
- Severity: minor
- Screen: held   Sizes: 80x24 (120x40 lacks the toggle)
- Evidence: `captures/before/held/80x24__parked-three.txt` last row: `Held │ Intercept on · 3 pending  1:1        ^F forward · ^P palette · M-; menu`. At 120x40: `^F forward · ^G go to · F8 mode · ^D drop · ^R recast · …` (`^G go to` and `F8 mode` outrank Drop; `^T intercept` is absent). Hints: `tools/proxy/intercept.rs:91-92,777`.
- Skill: Input, Focus, and Editing ("short footer for currently available actions… essential instructions visible while a task is running").
- Change: with a message held the footer always shows `^F forward · ^D drop` first; `^T intercept` follows when there is room.
- Acceptance: 80x24, one parked: the last row contains `^F forward · ^D drop`.
- Bucket: fix now
- Files: `tools/proxy/intercept.rs` (hint order/rank); give-way order in `ui/status_bar.rs` (group 1)
- Verified by: capture

### HELD-06  Help's "Here" section for Held does not list Forward, Drop or the intercept toggle
- Severity: minor
- Screen: held   Sizes: all
- Evidence: live at 120x40, `Tab` to Pending, `?`: `Here: global > proxy > list`, group `Proxy` holds only `Fix Content-Length (intercept)`; then `List`, then `Global · Application` …, `↓ 594 more`. Filtering `forward` finds `Forward intercepted message` under `Global · Proxy`. `Forward all` and `Toggle intercepting responses` have no key and so no help row.
- Skill: Input, Focus, and Editing ("contextual help view").
- Change: on Held the first help group lists Forward, Drop, Forward all, Toggle intercept, Responses, Fix Content-Length.
- Acceptance: Held, `?`: the rows `Forward intercepted message` and `Drop intercepted message` are visible without scrolling at 120x40.
- Bucket: fix now
- Files: `help.rs` (group 2); the bindings live in `[global]`
- Verified by: live run

### HELD-07  Pending list: `/` answers with a cut "not available yet", `Del` does nothing
- Severity: minor
- Screen: held   Sizes: all
- Evidence: live at 120x40, focus Pending, `/`: status row `Search or filter: not available y` (cut at the edge; `app.rs:3961`); help lists `Search or filter · /` under Here. `Del`: no change, no toast (baseline `Del` = delete or cancel the selected thing behind a confirm).
- Skill: Input, Focus, and Editing (footer and help true for the state); CONV-17, CONV-04.
- Change: `/` is not offered in help for this list (or says `No filter in Pending` within 44 cells); `Del` says what to press (`Ctrl+D drops`).
- Acceptance: Pending focused, `/`: the toast fits 80 columns; `?` has no `Search or filter` row under Here.
- Bucket: fix now
- Files: `tools/proxy/intercept.rs`; the generic toast in `app.rs` (shared)
- Verified by: live run

### HELD-08  Responses and WebSocket interception have no key and no menu row
- Severity: minor
- Screen: held, held-menu   Sizes: all
- Evidence: `captures/before/held-menu/120x40__message-open.txt` (rows: Forward, Drop, Forward all, Send to …, editor rows, Copy …, Line wrap, Line numbers; no intercept rows). `[ Responses off ]` is a mouse target only; `proxy.intercept_responses`, `proxy.intercept_ws_to_server/client`, `proxy.forward_all` are unbound (keymap.md §6). The WebSocket toggles are not on the screen at all, and the toolbar drops `[ Responses … ]` then `[ Forward all ]` when narrow (`tools/proxy/intercept_render.rs:169-184`).
- Skill: Input, Focus, and Editing › Mouse support (match keyboard actions); CONV-22.
- Change: the Held menu gets a section `Intercept on/off`, `Intercept responses ✓`, `WebSocket to server ✓`, `WebSocket to client ✓`; the toolbar shows which of these are on.
- Acceptance: Held, `Alt+M`: the four rows exist with `✓` for the ones that are on.
- Bucket: fix now (menu rows; no new chord)
- Files: `tools/proxy/mod.rs:1806` (group 4), `tools/proxy/intercept_render.rs`
- Verified by: capture, code

### HELD-09  Held menu at 80x24: editor rows push the copy rows off the menu
- Severity: minor
- Screen: held-menu   Sizes: 80x24
- Evidence: `captures/before/held-menu/80x24__message-open.txt`: 22 rows, `▾ 3 more`; seven editor rows (`Cut … Insert Oracle payload`) sit between the Send section and `Copy URL`; three of them are disabled (`nothing selected`). The menu also covers the lens chip and the toolbar from row 1.
- Skill: Responsive Behavior; CONV-20 (the tool's own rows visible without scrolling).
- Change: with no selection the editor section is one row (`Edit ▸`) or sits last, so queue, send and copy rows fit 80x24.
- Acceptance: 80x24, parked, `Alt+M`: no `▾ N more`, or only editor rows are below the fold.
- Bucket: fix now
- Files: `tools/proxy/mod.rs:1806` (group 4)
- Verified by: capture

### HELD-10  Nothing on the screen says what the browser gets, or how long it has waited
- Severity: minor
- Screen: held   Sizes: all
- Evidence: live: a dropped request ends as an abrupt close for the client (`curl` code `000` after 46 s), a held one waits with no limit (`hexe-core/src/intercept/controller.rs:211-213`; nothing in the TUI sets a timeout). The screen shows the queue time only (`01:10:20`, no `UTC` although Traffic writes `01:05:55 UTC`) and no age. Drop is one chord, immediate, not undoable.
- Skill: app-patterns › Live Data (freshness); Input, Focus, and Editing › Destructive action (consequence).
- Change: Pending rows show the age (`12 s`) next to the time; the first-use text for Drop says the client's connection is closed.
- Acceptance: park a request, wait 10 s: its Pending row shows an age of at least `10 s`.
- Bucket: needs owner decision (adds a column and wording). Options: (a) age column plus `UTC` on the info line; (b) age only on the info line; (c) leave. Recommend (a).
- Files: `tools/proxy/intercept_render.rs`
- Verified by: live run, code

### HELD-11  Toolbar: a disabled button differs by colour only, and the switch is labelled with a state
- Severity: polish
- Screen: held   Sizes: all
- Evidence: `captures/before/held/120x40__intercept-off-empty.ansi` row 2: `[ Forward ]`, `[ Drop ]`, `[ Forward all ]` in `38;2;99;106;118` (`text_disabled`, 3.3:1), same glyphs as when live (`tools/proxy/intercept_render.rs:103,112,121`). `[ Intercept is on ]` / `[ Intercept is off ]` name the state, and a click does the opposite. This corrects CONV-16's "Forward/Drop shown with nothing held": they are drawn disabled and have no click target.
- Skill: Visual Hierarchy and Accessibility ("pair status colors with text or shape"); GLOBAL-04.
- Change: with nothing held the three action buttons are not drawn (or drawn without brackets); the switch keeps its state wording but reads as a switch (`Intercept ● on` / `○ off`).
- Acceptance: NO_COLOR, empty queue: row 2 does not show `[ Forward ]` in the same form as with a held message.
- Bucket: needs owner decision (look). Options: (a) hide when unavailable; (b) drop the brackets when unavailable; (c) leave. Recommend (b).
- Files: `tools/proxy/intercept_render.rs`
- Verified by: capture (.ansi), code; NO_COLOR not captured

### LOGGER-01  The cleared log tells the user to right-click; the key and palette route are not named
- Severity: minor
- Screen: traffic-all   Sizes: all
- Evidence: `captures/before/traffic-all/80x24__cleared-empty.txt`:
  ```
                                     Log cleared
                      New requests from every tool appear here
                   Right-click › Show cleared and paused requests
  ```
  `tools/logger/render.rs:569-574`. Live: `Alt+M` on the empty list opens the menu with `Show cleared and paused requests` enabled. The toast says `the row menu shows it again` though no row exists.
- Skill: Input, Focus, and Editing (footer and instructions name available actions); CONV-10.
- Change: the line names the context-menu key from the live keymap (`Alt+M › Show cleared and paused requests`), and the footer of the cleared state offers it.
- Acceptance: clear the log: the third line contains the menu chord, not `Right-click` alone.
- Bucket: fix now
- Files: `tools/logger/render.rs`, `tools/logger/mod.rs`
- Verified by: capture, live run

### LOGGER-02  `Clear the log?` does not say how many rows, that it can be undone, or what `Enter` does
- Severity: minor
- Screen: dlg-logger-clear   Sizes: all
- Evidence: `captures/before/dlg-logger-clear/120x40__confirm.txt`:
  ```
  ┃      Every request logged so far leaves the Logger     ┃
  ┃      Proxy history and the other tools keep theirs     ┃
  ┃                 Y clears · Esc keeps it                ┃
  ┃                 [ Clear ]   [ Cancel ]                 ┃
  ```
  `tools/logger/mod.rs:586-597`. Cancel is the filled default; `Enter` closes without clearing (`120x40__default-button-enter`); `Right`, `Enter` clears (live). The key line sits directly under the body with no gap, and the trigger has no chord so only `Y` is named. Clearing is reversible (`Show cleared and paused requests`), yet it is styled like deleting.
- Skill: Input, Focus, and Editing › Destructive action (exact target, confirmation proportional to reversibility); CONV-02.
- Change: body reads `110 requests leave this view` / `Proxy history keeps them · Show cleared requests brings them back`; a blank line before the key line; the key line follows the CONV-02 ruling.
- Acceptance: with 22 rows, open the dialog: it contains `22 requests` and names the way back; `Enter` and `Esc` keep, `Y` clears.
- Bucket: fix now
- Files: `tools/logger/mod.rs`
- Verified by: capture, live run

### LOGGER-03  Source chips disappear with width and with the crumbs; then only the palette can set them
- Severity: minor
- Screen: traffic-all   Sizes: 120x40, 200x60 (and 80x24 for the status chips)
- Evidence: 80x24 `from proxy recast ritual ffuf  2xx 3xx` (`80x24__data.txt`); 120x40 `from proxy recast` (`120x40__data.txt`); 120x40 paused `from proxy`; 120x40 with a host crumb no chips at all (`120x40__error-reset.txt`: `all · Proxy · GET · 127.0.0.1:21200    2 flows`); 200x60 live with crumb `· 127.0.0.1:9008`: `from proxy` only (`200x60__a05-chip-recast-clicked.txt`). `logger.filter.*` are unbound; the row menu has no source rows.
- Skill: Responsive Behavior (content priorities); Mouse support; CONV-23, CONV-22.
- Change: the source chips are the Logger's reason to exist and outrank the folded crumbs; a wider screen never shows fewer chips; the row menu gets a `Show from ▸` submenu.
- Acceptance: 120x40 and 200x60 in the example project: `proxy recast ritual ffuf` all visible on row 1.
- Bucket: fix now
- Files: `tools/logger/render.rs`; context-line give-way in `tools/proxy/render.rs` (group 4)
- Verified by: capture, live run

### LOGGER-04  An unreadable filter term gives an empty list and no error
- Severity: minor
- Screen: traffic-all   Sizes: all
- Evidence: `captures/before/traffic-all/80x24__filter-invalid.txt`: `/ status:abc … 0 of 22` then `No matching requests / 22 requests hidden by the filter / x clears filters`. `tools/proxy/filter.rs:180` (a term with an unreadable value).
- Skill: empty/error states say what happened; CONV-09.
- Change: the filter slot or the empty state says `status:abc is not a status (404, 4xx, 400-499)`.
- Acceptance: `/status:abc`, `Enter`: the screen names the bad term.
- Bucket: fix now
- Files: `tools/logger/render.rs`, `tools/proxy/filter.rs` (group 4)
- Verified by: capture

### LOGGER-05  With rows in the log the footer never offers pause; the resume toast is cut
- Severity: minor
- Screen: traffic-all   Sizes: 80x24, 120x40
- Evidence: `120x40__data.txt` last row: `Enter open · ^G go to · F8 mode · ^R recast · M-I ritual · F9 points · ^P palette · Space menu` (no `p pause`; it appears only in the empty state, `120x40__empty-temp.txt`, and as `p resume` while paused). Live at 120x40 after resume: `Logging resumed · 5 left out · Show cleared and paused reque` (`tools/logger/mod.rs:516`), over the 44-cell budget.
- Skill: Input, Focus, and Editing (footer for available actions); CONV-04.
- Change: `p pause` outranks `F9 points` and `M-I ritual` on the Logger list; the resume toast is `Logging resumed · 5 left out`.
- Acceptance: 120x40 Logger with rows: last row contains `p pause`; the resume toast fits 80 columns.
- Bucket: fix now
- Files: `tools/logger/mod.rs`
- Verified by: capture, live run

### LOGGER-06  Empty panes name the wrong place and, with the proxy stopped, a dead address
- Severity: minor
- Screen: traffic-all   Sizes: all
- Evidence: `120x40__data.txt`: `No request selected / Select one in Logger` under a context line that says `Traffic  all` (`tools/logger/mod.rs:116,124`). `captures/before/traffic-all/120x40__a05-proxy-stopped-empty.txt`: `Browse through 127.0.0.1:8080 or send one from Recast` with `Proxy stopped` in the status row. Nothing on the screen says that `all` is every tool's traffic; the crumb `all · Proxy` reads like a second view name (it is the folded Tool column).
- Skill: Visual Hierarchy and Accessibility (meaningful labels); CONV-10 (CONV-11 for the naming as a whole).
- Change: `Select a row in the list`; the browse line is replaced by the stop reason when the listener is down; the folded tool crumb reads `from proxy`.
- Acceptance: Logger with no selection: no `Logger` in the pane text; proxy stopped: no `Browse through`.
- Bucket: fix now
- Files: `tools/logger/mod.rs`, `tools/logger/render.rs`
- Verified by: capture, live run

### LOGGER-07  The view keeps scrolling under a selection in mid-list until that row reaches the top
- Severity: polish
- Screen: traffic-all   Sizes: all
- Evidence: live at 120x40: selection on #43 (row 24 of the pane), 41 requests arrive: the list scrolled 21 rows, #43 ended on the first row, then `20 new ↓` appeared (`captures/before/traffic-all/120x40__a05-new-rows-while-scrolled-back.txt`). With the wheel the viewport is stable from the first row. Follow is never named on screen; only its absence is (`N new ↓`), and the badge replaces the `/ filter…` slot.
- Skill: Choose the Layout from the Work ("Follow mode is explicit; scrolling back stops auto-follow"); app-patterns › Live Data (stable viewport).
- Change: moving the selection off the last row stops the follow at once, as the wheel does.
- Acceptance: select a row 10 above the end, send 30 requests: the selected row stays on the same screen row and the badge counts 30.
- Bucket: needs owner decision. Options: (a) as above; (b) keep and show a `following` chip while the tail is followed; (c) leave. Recommend (a).
- Files: `tools/logger/mod.rs`, shared table in `tools/proxy/table.rs` (group 4)
- Verified by: live run

### LOGGER-08  Count on the context line has three forms
- Severity: polish
- Screen: traffic-all   Sizes: all
- Evidence: `22` (`120x40__data.txt`), `2 flows` (`120x40__error-reset.txt`), `105 flows` while paused, `0 of 22` filtered, `2 of 22 flows` (`80x24__filter-structured.txt`).
- Skill: Visual Hierarchy and Accessibility (stable labels); CONV-12.
- Change: always `N requests` / `N of M` (the Logger's own noun in its dialogs and empty states is "requests").
- Acceptance: no bare number at the right end of row 1 at any of the three sizes.
- Bucket: fix now
- Files: `tools/logger/render.rs`
- Verified by: capture

## Noticed, left alone

- Rail at 200x60 clips the proxy block: ` Intercept on · 3│` (`held/200x60__parked-three.txt`); rail count `Traffic –` while the `all` view is shown (`traffic-all/200x60__data.txt`). Group 1.
- Tip strips take 3 of 24 rows on Held at 80x24 and tell an unrelated fact while requests are held (`HEXE asks before it sends anything out of scope`, `held/80x24__after-drop.txt`). Group 17.
- While a toast is shown the Held footer has no Forward/Drop hint (`held/120x40__forwarded-one.txt`); shared status-row rule, group 1.
- Clicking the project label in the context line at 200 columns opens `Open project` with one click and no hover cue (live). Group 1/17.
- A held context menu opened from the editor redraws the pane title as unfocused (`held-menu/120x40__message-open.txt`, `─ Intercept · request 1 of 3 ─`). Group 3.
- Logger list footer offers `F9 points` with the list focused (`traffic-all/120x40__data.txt`). Group 12.
- Help prints the absolute project path (`/home/user/.cache/…`). Group 2.

## Could not verify

- NO_COLOR and 16-colour rendering of Held and the Logger (not captured; judged from `.ansi` attributes and conventions §1.2).
- `Ctrl+Shift+I` and other kitty-only chords (tmux).
- The framing warning (`! Content-Length 12 ≠ body 15`) and `Alt+K`; intercepted WebSocket messages; a response held while its request's client disconnects.
- Mouse drag of the Held message/Pending boundary; a click on a source chip (my click landed on the project label, see above; the chip action was confirmed only through the palette capture `120x40__chip-recast-off`).
- Behaviour of the Logger under a fast stream (hundreds of rows per second).

## Extra captures taken

- `captures/before/held/120x40__a05-tour-key-typed-into-held`
- `captures/before/held/120x40__a05-proxy-stopped-intercept-on`
- `captures/before/traffic-all/120x40__a05-proxy-stopped-empty`
- `captures/before/traffic-all/120x40__a05-new-rows-while-scrolled-back`
- `captures/before/traffic-all/120x40__a05-paused-5-left-out`
- `captures/before/traffic-all/200x60__a05-chip-recast-clicked` (shows the `Open project` picker opened by a mis-aimed click, and the context line with one source chip)
