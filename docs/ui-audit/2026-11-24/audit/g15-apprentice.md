# Group 15: Apprentice (`g15-apprentice`)

Screens: `ovl-apprentice`, `menu-apprentice-about`, `menu-apprentice-chip`, `dlg-apprentice`, `apprentice-lens`.
Paths are relative to `crates/hexe-tui/src/`. Captures are under `captures/before/`; mine carry `a15-` in the state name.

## Summary

1. The trust-critical part is good: a pending send shows method, URL, cage verdict, the exact bytes, masked credentials, Deny as default and approval by digest. It is broken at 80x24, where the sheet cuts off the body and all four buttons and cannot scroll (APPRENTICE-01).
2. In the example project (what a newcomer opens first) the Off screen offers `[ Start ]`, which can never work there (APPRENTICE-02).
3. `Esc` or a click outside the window denies a waiting request without asking, while leaving the lens asks with Stay as default (APPRENTICE-03). Tier 2 starts from the palette with no question, while Settings asks (APPRENTICE-05).
4. Help opened from the window describes the tool underneath and files every Apprentice key under "not active in this pane" (APPRENTICE-04).
5. 19 findings: 1 blocker, 4 major, 12 minor, 2 polish; 17 fix now, 2 owner decision. No model, API key or non-loopback host was used; cards were produced with a hand-written loopback MCP client.

## Works well, leave alone

- The pending Send card (`apprentice/cards.rs:564-599`, `request_view.rs`): `Send POST <url> · needs you`, `cage in scope`, `request 172 B · exactly as it will be sent`, the head and body, `Cookie: ••• (24 B)` masked until `[ Show values ]`, `[ Deny ]` first and filled, `[ Approve ]` last (`ovl-apprentice/120x40__a15-pending-send-card.txt`). Approve names the digest of what was shown (`app_window.rs:1344-1348`).
- `y`/`n` act only on the focused pending card (`app_window.rs:654-665`); `Enter` on a pending card is Deny. In the Off state and on a note card `y`/`n` do nothing (checked live). No clash with dialog `y`/`n`: a dialog is its own overlay.
- The footer while a request waits: `y approve · n deny · … · Sh-F9 halt · Esc hide = deny`; `Sh-F9 halt` is pinned at 80, 120 and 200 columns whenever the server runs, with the window open or closed (`ovl-apprentice/80x24__a15-tier1-hints.txt`, `shell-status-bar/80x24__apprentice-chip-running.txt`; `ui/status_bar.rs:125,241-246`, `apprentice/mod.rs:525-537`).
- The lens detail of a pending send adds `The Apprentice cannot send without you. Deny is the default; Approve sends it once, inside your scope.` and fits 80x24 (`apprentice-lens/80x24__a15-inbox-pending-send-opened.txt`).
- The refusal card: `cage dropped GET http://127.0.0.2:23702/outside · out of scope (no include rule covers it) · Nothing was sent.` and the cage view's `Dropped 1 · last 50` row (`apprentice-lens/120x40__a15-refusal-detail.txt`, `…__a15-cage-data.txt`).
- The cage view while Off: tier, tools "when started", scope, `Nothing reads this project and nothing is sent while it is off` (`apprentice-lens/120x40__cage-off.txt`). This is the best explanation of the Apprentice anywhere in the app.
- Hostile client text: a note with ESC, an OSC title, U+202E, U+200B, BEL, CRLF, emoji ZWJ and 100 wide characters is drawn as `\x1b]0;pwned\x07evil\u{202e}gnp.exe`, wrapped and cut at 4 rows; 0 OSC and 0 raw U+202E in the captures (`apprentice-lens/120x40__a15-hostile-note-detail.{txt,ansi}`, `ovl-apprentice/120x40__a15-halted-with-cards.txt`).
- The inbox keeps the selection on the same handoff when new rows arrive above it (checked live).
- The chip menu's disabled row gives its reason: `Halt   the server is not running` (`menu-apprentice-chip/200x60__off-rail-right-click.txt`).
- Window placement: 68 columns bottom-right from 100 columns, a sheet below; the tool behind stays undimmed and scrollable. Fine at 120 and 200.

## Findings

### APPRENTICE-01  At 80x24 a waiting request's body and all its buttons are cut off and cannot be reached
- Severity: blocker
- Screen: `ovl-apprentice`   Sizes: 80x24 (any height under about 28 rows below 100 columns)
- Evidence: `ovl-apprentice/80x24__a15-pending-send-card.txt`, last rows:
  ```
     Content-Type: application/json
     Content-Length: 23
   > prompts come from your MCP client · 1 connected
   Apprentice │ Intercept off   y approve · n deny · Sh-F9 halt · Esc hide = deny
  ```
  The body row `{"qty":99,"price":0.01}` and `[ Deny ] [ View request ] [ Show values ] [ Approve ]` are missing; at 120x40 and 80x30 they are there. `PgDn`, `Down` and the wheel change nothing (`80x24__a15-pending-send-card-pgdn.txt` is identical). No "more" cue. `y` still approves, `Right` moves a filled button nobody can see, `Enter` then presses it. Sheet height is fixed at half the screen (`apprentice/render.rs:83-91`).
- Skill: Responsive Behavior ("Keep the selected item visible"; broken at a supported size); Input, Focus, and Editing › Destructive action (exact target and consequence).
- Change: at 80x24 the user sees the whole request preview and the button row before `y` can act, or the sheet shows a clear `↓ N more · z open` line and scrolls. `z open` returns to the footer at 80 columns while a request waits (the lens shows the full card at 80x24).
- Acceptance: 80x24, Tier 2, a client sends a `POST` with a body: the capture contains the body row and `[ Deny ]`, or `↓` with a count and `PgDn` brings them into view.
- Bucket: fix now
- Files: `apprentice/render.rs` (placement, card clipping), `apprentice/mod.rs` (hints)
- Verified by: live run (loopback MCP client, request denied, nothing sent)

### APPRENTICE-02  In the example project `[ Start ]` is offered and can never work
- Severity: major
- Screen: `ovl-apprentice`   Sizes: all
- Evidence: `ovl-apprentice/120x40__a15-example-start-unavailable.txt`:
  ```
  ┃ Apprentice unavailable.                                          ┃
  ┃ The Apprentice is unavailable in the example project. See the    ┃
  ┃ log.                                                             ┃
  ┃ [ Retry ]                                                        ┃
  ┃ > Apprentice is off · ^P › Start the Apprentice                  ┃
  ```
  Before the press the same window says `[ Start ]  starts it at Tier 1` (`120x40__off.txt`). After it: `[ Retry ]` (fails again, same toast), `See the log` (there is nothing to see), footer still `Enter start` (`120x40__a15-example-unavailable-retry-hints.txt`), prompt still advertises the palette route. `apprentice/render.rs:1522-1530` (unavailable copy), `:1564-1591` (Off copy), `app_window.rs:352-381`.
- Skill: Input, Focus, and Editing ("short footer for currently available actions"); CONV-17.
- Change: in the example project the Off screen says so up front: what the Apprentice is, that it is not available in the example project, and that a saved or temporary project of your own can start it. No Start, no Retry, no `See the log`, no `Enter start` hint.
- Acceptance: `hexe --example`, `Alt+Shift+A`: no `[ Start ]`; the text names the example project; `Enter` does nothing or says the same in a toast.
- Bucket: fix now
- Files: `apprentice/render.rs`, `apprentice/mod.rs` (hints), `apprentice/app_window.rs`
- Verified by: live run

### APPRENTICE-03  `Esc` or a click outside the window denies a waiting request without asking; the lens asks
- Severity: major
- Screen: `ovl-apprentice`, `dlg-apprentice`   Sizes: all
- Evidence: window open on a pending `POST`, one `Esc`: `ovl-apprentice/120x40__a15-esc-hide-denied-toast.txt` last row `! Window hidden · denied POST http://12…ext=/admin`; the client got `denied`. The lens was open behind the window and still showed the request. Leaving the lens instead opens `Leaving denies 1 pending request` with `[ Stay ]` filled (`dlg-apprentice/120x40__a15-leaving-denies.txt`). Code: `app_window.rs:338-349` (hide denies), `:511-517` (backdrop click hides), `:1431-1464` (lens asks). The footer does say `Esc hide = deny`, but `Esc` is the app's "one layer back, never destructive" key (conventions 1.1) and a stray click outside does the same.
- Skill: Input, Focus, and Editing › Destructive action ("confirmation proportional to reversibility"); Modal dialog.
- Change: the window and the lens behave the same when a request waits.
- Acceptance: pending request, window focused, `Esc`: either the Stay-default question appears, or the request is still pending afterwards.
- Bucket: needs owner decision (the spec, `docs/ux/apprentice.md` §3.3, makes hide = deny on purpose). Options: (a) `Esc` and an outside click ask the same Stay-default question as the lens; (b) hiding the window keeps the request waiting while the lens or chip still shows it (`needs you` on the chip), and only halt, quit or leaving both surfaces deny; (c) keep, but an outside click no longer hides while a request waits. Recommend (a): smallest change, same fail-closed rule.
- Files: `apprentice/app_window.rs`
- Verified by: live run

### APPRENTICE-04  Help opened from the window shows the tool underneath; the window's own keys are listed as "not active in this pane"
- Severity: major
- Screen: `ovl-apprentice` (help)   Sizes: all
- Evidence: `ovl-apprentice/120x40__a15-help-from-window.txt`: `Here: global > proxy > history > list`, groups `History table`, `Proxy`, `List`. Filtered for "approve" (`120x40__a15-help-apprentice-keys-elsewhere.txt`):
  ```
  ┃ ── Elsewhere · not active in this pane ──
  ┃ Apprentice
  ┃   Approve pending agent send ····· y
  ```
  The window is parked before help opens (`app_window.rs:540-553`), so help computes the chain of the pane below.
- Skill: Input, Focus, and Editing ("a short footer … and a contextual help view").
- Change: `?` from the window shows `Here: apprentice` (or `apprentice_prompt > text_input > apprentice`) with Approve, Deny, Accept, Discard, Delete, button left/right, Open lens, Halt first.
- Acceptance: `Alt+Shift+A`, `?`: the `Here:` line names the Apprentice and `y`, `n`, `a`, `d`, `x`, `z` are above the "Elsewhere" rule.
- Bucket: fix now
- Files: `apprentice/app_window.rs`, `help/*`, `app.rs` (context chain while the window is stacked)
- Verified by: live run

### APPRENTICE-05  Tier 2 (the tier that can send) starts from the palette with no question; the Off text contradicts Settings
- Severity: major
- Screen: `ovl-apprentice`, `dlg-apprentice`   Sizes: all
- Evidence: `Ctrl+P`, `Tier 2`, `Enter` (`ovl-apprentice/120x40__a15-palette-tier2.txt`) → the server listens at once; only a toast, cut at 120 columns: `! Apprentice MCP server listening on 127.0.0.1:8072 · Tier 2 scope-caged send (local only)`. `app_window.rs:698` (`Cmd::StartTier2 => self.apprentice_start(Tier::Send)`). Settings asks `Start the Apprentice at Tier 2?` (`tools/settings/model_setup.rs:165`). The Off text says `Tier 2 (scope-caged send) is started from the palette only.` (`apprentice/render.rs:1586-1589`), which is not true either. A palette row is one mistyped filter away from Tier 1's row.
- Skill: Input, Focus, and Editing › Destructive action (consequence stated before the act).
- Change: every route to Tier 2 shows the same question, with the scope it will be allowed to reach (`include 127.0.0.1` or `no include rules · it can reach nothing`) and Cancel as default. The Off text names both routes or neither.
- Acceptance: palette `Start the Apprentice (Tier 2…)`, `Enter`: a dialog titled `Start the Apprentice at Tier 2?` appears; `ss -ltn | grep 8072` is empty until it is confirmed.
- Bucket: fix now (reuses the existing dialog)
- Files: `apprentice/app_window.rs`, `apprentice/render.rs`, `tools/settings/model_setup.rs`
- Verified by: live run

### APPRENTICE-06  Below 150 columns nothing shows the Apprentice or its state until it has run once
- Severity: minor
- Screen: `menu-apprentice-chip`, status row   Sizes: 80, 120
- Evidence: `ovl-apprentice/120x40__closed-chip-absent.txt` last row `Hits │ Intercept off │ ◆ temporary   t source · …` (no chip). After a start and halt the chip stays as `Apprentice ○ off · 0 new` (my run; `shell-status-bar/120x40__apprentice-chip-after-halt.txt`). `ui/status_bar.rs:1388-1393` hides the chip unless `running || ran`. At 200 columns the rail always shows `Apprentice 0 / ○ off`. The window's chord (`Ctrl+Shift+A` / `Alt+Shift+A`) is in no footer; the Space menu has only the lens row `Apprentice 0`.
- Skill: Visual Hierarchy and Accessibility (status paired with text); Responsive Behavior (state kept when a panel collapses).
- Change: the state is readable at every width, the same before and after the first run.
- Acceptance: fresh start at 120x40: the status row or context line shows the Apprentice's state, and a click on it opens the window.
- Bucket: needs owner decision (status-row real estate). Options: (a) show `○ off` as a muted chip whenever the rail is hidden and there is room, giving way first; (b) never show it while off, and also drop it after a halt, so "no chip" always means off; (c) leave. Recommend (a).
- Files: `ui/status_bar.rs`
- Verified by: capture + live run

### APPRENTICE-07  The Off screen does not say what the tiers mean or that leaving it off is fine
- Severity: minor
- Screen: `ovl-apprentice`, `apprentice-lens` (inbox, thread, activity)   Sizes: all
- Evidence: `ovl-apprentice/120x40__off.txt`: `It lets an MCP client, or a local model, read this project and hand work back to you. / Read-only and local by default. Nothing is sent to any target. / [ Start ]  starts it at Tier 1 · ^P › Start the Apprentice / Tier 2 (scope-caged send) is started from the palette only.` "Tier 1" is never tied to "read-only"; "scope-caged send" is jargon; "MCP client" is not explained; nothing says it stays off until started. The lens inbox while Off says only `No handoffs yet … M-Sh-A opens the window.` (`apprentice-lens/120x40__inbox-off.txt`); thread `No conversation yet` and activity `No tool calls yet` have no next step (`…__thread-off.txt`, `…__activity-off.txt`). The cage view has the good text.
- Skill: Visual Hierarchy and Accessibility (meaningful labels); conventions 1.7 (empty state names the next key).
- Change: Off window, in this order: one line what it is ("an AI assistant: your own client over MCP, or a model you configure"), `Tier 1 reads this project and never sends`, `Tier 2 may also send, only inside your scope, and asks before any change`, `It stays off until you start it`. The three lens empty states add `The Apprentice is off · <key> opens the window to start it` while off.
- Acceptance: Off window at 80x24 and 120x40 contains "never sends", "inside your scope" and "stays off"; lens thread and activity empty states name a key.
- Bucket: fix now
- Files: `apprentice/render.rs:1564-1591`, `tools/apprentice/render.rs:897-930,1218,1419`
- Verified by: capture

### APPRENTICE-08  The `about` line and "What the question is about" do nothing, silently, while there is no prompt
- Severity: minor
- Screen: `menu-apprentice-about`   Sizes: all
- Evidence: `menu-apprentice-about/120x40__off-click-does-nothing.txt` and `…__off-palette-does-nothing.txt` (window unchanged, no toast). `app_window.rs:672-678`: `Cmd::AboutMenu => { if enabled { … } return; }`. The line still reads `about  no selection attached` and is a click target (`apprentice/render.rs:447`) while off and while only an MCP client is connected (`120x40__a15-pending-send-card.txt`), where nothing can be attached at all.
- Skill: CONV-17 (never silent).
- Change: with no usable prompt the `about` line is not drawn as a control (or is hidden), and the palette row toasts why (`Nothing to attach to · the Apprentice has no prompt here`).
- Acceptance: Off window, click `about`: a toast with the reason, or no hover style on the line.
- Bucket: fix now
- Files: `apprentice/app_window.rs`, `apprentice/render.rs`
- Verified by: capture + code

### APPRENTICE-09  `x` deletes a note at once: no question, no toast, no way back
- Severity: minor
- Screen: `ovl-apprentice`, `apprentice-lens`   Sizes: all
- Evidence: live: note card focused (`ovl-apprentice/120x40__a15-note-card.txt`, footer `Enter accept · d discard · x delete`), `x`: the card is gone, the status row shows only hints. `app_window.rs:1336-1342` (`CardButton::Delete => match api.delete_handoff(id)`), no dialog. `Delete finished handoffs` does ask (`app_window.rs:1505`). On every other list `x` clears filters and deletion is `Del` behind a Cancel-default confirm (conventions 1.1, CONV-08).
- Skill: Input, Focus, and Editing › Destructive action.
- Change: deleting a handoff says what was deleted (`Deleted note · <title>`), and an unreviewed (quarantined or pending-import) one asks first like the other deletes.
- Acceptance: note card, `x`: a dialog naming the note with Cancel filled, or at least a toast naming it.
- Bucket: fix now (the letter itself is CONV-08, owner's)
- Files: `apprentice/app_window.rs`, `tools/apprentice/mod.rs`
- Verified by: live run

### APPRENTICE-10  The "View request" dialog: title cut without a mark, two buttons that do the same, wrong place in the status row
- Severity: minor
- Screen: `dlg-apprentice`   Sizes: 120 (80 by code)
- Evidence: `dlg-apprentice/120x40__a15-view-request.txt`:
  ```
  ┏ Request · POST http://127.0.0.1:23702/json?id=7&next=/a┓
  ┃   Enter or Esc closes · nothing is approved or denied  ┃
  ┃                  [ Close ]   [ Back ]                  ┃
   Map › Request · POST http://127.0.0.1:23702/json?id=7&next=/admin │ …
  ```
  `app_window.rs:1399-1425`: `Dialog::confirm(ToolId::Transmuter, …, "Close", …).with_cancel("Back")`.
- Skill: Input, Focus, and Editing › Modal dialog; CONV-04 (cut ends in `…`), CONV-24.
- Change: one `[ Close ]` button; the title ends in `…` when cut; the status row reads `Apprentice › Request · POST …`.
- Acceptance: the capture has one button, a `…` before `┓`, and `Apprentice ›` at the start of the last row.
- Bucket: fix now
- Files: `apprentice/app_window.rs`, `dialog.rs`
- Verified by: live run

### APPRENTICE-11  "Leaving denies" dialog uses the `Tab then Enter` key line
- Severity: minor
- Screen: `dlg-apprentice`   Sizes: all
- Evidence: `dlg-apprentice/120x40__a15-leaving-denies.txt`: `Tab then Enter leaves · Esc stays` / `[ Leave ]   [ Stay ]`; `app_window.rs:1452`, `d.accelerators = false` (`:1461`). At 80x24 it fits (`80x24__a15-leaving-denies.txt`).
- Skill: CONV-02 (local-fix ruling: majority key line, `Y` confirms).
- Change: key line in the majority form (`Y leaves and denies · Esc stays`), `Y` works.
- Acceptance: pending request in the lens, `Ctrl+G`, `t`, `y`: the lens is left and the toast names the denied request; `Enter` and `Esc` stay.
- Bucket: fix now
- Files: `apprentice/app_window.rs:1441-1463`
- Verified by: live run

### APPRENTICE-12  The lens view switcher disappears when the inbox has rows
- Severity: minor
- Screen: `apprentice-lens`   Sizes: 120 (two columns)
- Evidence: empty inbox, `apprentice-lens/120x40__inbox-off.txt` row 1: `Apprentice  inbox  thread  activity  cage  memory       │ Nothing selected`. With one handoff, `…/120x40__a15-inbox-pending-send.txt` row 1: `Apprentice  inbox                                 1 new │ Send POST …`. The four other views are gone although 31 cells are free; only `M-Right view` in the footer (not shown in that state: `Enter deny · y approve · Sh-F9 halt · ^P palette · Space menu`) leads to them.
- Skill: Responsive Behavior (constraints and content priorities); CONV-23 (what a narrow layout shows is not fewer when there is room).
- Change: the five view names stay on the context line whenever they fit beside the count.
- Acceptance: 120x40, one handoff: row 1 contains `inbox  thread  activity  cage  memory` and `1 new`.
- Bucket: fix now
- Files: `tools/apprentice/render.rs` (context line), `shell/` context-line give-way
- Verified by: live run

### APPRENTICE-13  Memory view: the footer offers `Right version · x delete` with no file
- Severity: minor
- Screen: `apprentice-lens` (memory)   Sizes: all
- Evidence: `apprentice-lens/120x40__memory-off.txt`: body `No memory yet`, last row `Right version · ^G go to · F8 mode · x delete · M-Right view …`; at 80x24 `Right version` is one of three hints left (`80x24__memory-off.txt`). `tools/apprentice/mod.rs:223`. The header line ends in a dangling `· Settings ›` (`tools/apprentice/render.rs:501`).
- Skill: Input, Focus, and Editing ("footer for currently available actions").
- Change: with no memory file the footer shows the view keys only; `Settings ›` reads as a target (`Settings › Apprentice`).
- Acceptance: memory view, no files: no `version`, no `delete` in the last row.
- Bucket: fix now
- Files: `tools/apprentice/mod.rs`, `tools/apprentice/render.rs`
- Verified by: capture

### APPRENTICE-14  Compact chords in body text
- Severity: minor
- Screen: `ovl-apprentice`, `apprentice-lens`   Sizes: all
- Evidence: `M-Sh-A opens the window.` (`apprentice-lens/120x40__inbox-off.txt`, `tools/apprentice/render.rs:923`); `^P › Start the Apprentice` twice in the Off window (`ovl-apprentice/120x40__off.txt`, `apprentice/render.rs:538`). With the Space menu open over the window the same text becomes `p › Start the Apprentice` (`ovl-apprentice/120x40__a15-space-menu-from-window-off.txt`), a row letter that means nothing once the menu closes.
- Skill: CONV-01 (local-fix ruling: full spelling outside the status row).
- Change: `Alt+Shift+A opens the window`, `Ctrl+P › Start the Apprentice`; the route text does not change while another overlay is open.
- Acceptance: no `^`, `M-`, `Sh-` above the last row in the Off window and the lens empty states.
- Bucket: fix now
- Files: `tools/apprentice/render.rs:923`, `apprentice/render.rs:538-560`
- Verified by: capture + live run

### APPRENTICE-15  The prompt's newline and editing keys are shown nowhere
- Severity: minor
- Screen: `ovl-apprentice` (prompt)   Sizes: all
- Evidence: code only. Hints with the prompt focused are `Enter send · Tab card · z open · Sh-F9 halt · Esc hide` (`apprentice/mod.rs:463-490`); `apprentice.newline` is `Shift+Enter` (kitty only) with `Alt+Enter` as fallback (`keymap.md` §`[apprentice_prompt]`); `Ctrl+A/E/U/K/W`, word moves and `Up`/`Down` history are hard-coded (`apprentice/prompt.rs:190-220`) and in no help group. Paste is inserted as text and does not send (`prompt.rs:181-184`), which is right.
- Skill: Input, Focus, and Editing (footer, contextual help; fallback bindings).
- Change: with the prompt focused the footer shows the deliverable newline chord (`M-Enter newline` under a legacy terminal); help's Apprentice prompt group lists history and the line-editing keys.
- Acceptance: prompt focused under tmux: last row contains `newline`; `?` filtered for "prompt" lists Previous prompt and the editing keys.
- Bucket: fix now
- Files: `apprentice/mod.rs`, `help/*`
- Verified by: code only

### APPRENTICE-16  Actions reachable only through the palette; the lens row menu cannot approve or deny
- Severity: minor
- Screen: `apprentice-lens`, `menu-apprentice-chip`   Sizes: all
- Evidence: code only. 21 actions have no default chord (`keymap.md:1281`). Reachable otherwise: Start (button), the five views (chips, `Alt+Right`), attach rows (about menu). Palette only: `apprentice.start_tier2`, `stop` (also `Esc` while answering), `clear_finished`, `new_main_thread`, `new_task`, `observe_toggle`, `memory_wipe`, `task_close`, `thread_delete`. The lens row menu holds Open, Import, Copy, Transmuter, Discard, Delete (`tools/apprentice/mod.rs:1223-1255`): no Approve, Deny, Accept or View request. The chip menu holds Open window, Open lens, Halt only (`app.rs:4733`).
- Skill: owner's parity rule (CONV-22); Input, Focus, and Editing.
- Change: the row menu of a pending request leads with `Deny`, `View request…`, `Approve`; of a note with `Accept`; the chip menu gains `Start (Tier 1, read-only)` when off and `Delete finished handoffs…`. No new chords.
- Acceptance: right click a pending row in the inbox: the menu's first rows are Deny, View request…, Approve.
- Bucket: fix now
- Files: `tools/apprentice/mod.rs`, `app.rs:4733`
- Verified by: code only

### APPRENTICE-17  Start toast is longer than the toast budget and is cut
- Severity: minor
- Screen: status row   Sizes: 80, 120
- Evidence: `ovl-apprentice/80x24__tier1-listening.txt` last row: `Apprentice │ Intercept off Apprentice MCP server listening on 127.0.0.1:8072 …`; the tier, the one fact that matters, is cut. At 120 the Tier 2 warning fills the row to the last cell. `app_window.rs:362-371`.
- Skill: CONV-04 (toast written to 44 cells); conventions 1.8.
- Change: `Apprentice on · Tier 1 read-only · 127.0.0.1:8072` (tier first).
- Acceptance: 80x24, start: the toast contains `Tier 1`.
- Bucket: fix now
- Files: `apprentice/app_window.rs:362-371`
- Verified by: capture + live run

### APPRENTICE-18  Activity log: one drop is two rows, one of them shouting; old rows have no date
- Severity: polish
- Screen: `apprentice-lens` (activity, thread)   Sizes: all
- Evidence: `apprentice-lens/120x40__a15-activity-data.txt`:
  ```
  13:57:53  send_request      cage dropped GET http://127.0.0.2:23702/outside
  13:57:53  send_request      DROPPED GET http://127.0.0.2:23702/outside — scope cage: out of scope (n…  dropped
  04:33:47  disconnected      client 127.0.0.1:34120
  ```
  The `04:33:47` row is nine hours older and reads as later the same day. Thread view: `client · send_request ok` directly above `Send POST … · denied` (`…__a15-thread-data.txt`).
- Skill: app-patterns › Live Data ("update freshness"); Visual Hierarchy.
- Change: one row per drop in sentence case; a day separator or date when the day changes; a tool call that ended in a denied send reads `denied`, not `ok`.
- Acceptance: one out-of-scope send gives one activity row; no `DROPPED`.
- Bucket: fix now
- Files: `tools/apprentice/render.rs:1419-1500`, engine activity strings
- Verified by: live run

### APPRENTICE-19  The window's prompt row says `waiting for an MCP client` after a client has come and gone
- Severity: polish
- Screen: `ovl-apprentice`   Sizes: all
- Evidence: `ovl-apprentice/120x40__a15-note-card.txt`: a Note card from the client above `> waiting for an MCP client · listening on 127.0.0.1:8072`. `apprentice/render.rs:575-585`.
- Skill: app-patterns › Live Data (unavailable vs zero).
- Change: `no MCP client connected · listening on …` once any client has been seen.
- Acceptance: after a client disconnects the prompt row does not say `waiting`.
- Bucket: fix now
- Files: `apprentice/render.rs`
- Verified by: live run

## Noticed, left alone

- CONV-18 on this lens: the first-visit `Tour · Apprentice` box covered the inbox row of a pending request, and the `Enter` that dismissed it also opened the row (`apprentice-lens/80x24__a15-inbox-pending-send.txt`). In the opened detail `Enter` is Deny, so a second dismissing key would deny.
- GLOBAL-01 applies to card titles holding `👍🏽🇩🇪` (title cut one cell early in `ovl-apprentice/120x40__a15-halted-with-cards.txt`).
- The lens line `your pentest data never leaves this box` is replaced by `tool results go to your MCP client` once a client is connected (`apprentice-lens/120x40__a15-inbox-pending-send.txt`); good, but I could not see the remote-model variant.
- Map `a` on a host in a temporary project: `Start the target scope? … Tools may run there without asking` with `[ Add to scope ]` filled (group 11).
- `Halted at 13:58:21.` and the activity times carry no `UTC` while Traffic's exchange line does.
- conventions.md 1.1 lists `x` = "delete note in Apprentice" without noting it has no confirm (APPRENTICE-09).

## Could not verify

- Everything that needs the built-in model: the enabled prompt (typing, `Enter` send, `Alt+Enter` newline, history, `answering… · Esc stops`), the about menu with rows, threads and tasks, the thread strip, memory files, versions and proposals, the observer, the `Remote model endpoint` and `Observe through a remote model` consents, `Start a new main thread`, `Wipe Apprentice memory`, `Delete the task`, memory revert and delete dialogs. Code read only.
- Recipe and Check cards, `Import recipe`, `Delete finished handoffs` (not exercised to save runs; code read).
- `y` on a pending card (never approved anything), the retarget guard, `[ Show values ]`.
- `Ctrl+Shift+A`, `Shift+Enter`, thread chords (kitty only; not deliverable under tmux).
- NO_COLOR and 16-colour rendering of the filled card button and the active view chip (not captured for this group; shared widgets per conventions 1.2).
- The window at 200 columns with a pending card was captured (`ovl-apprentice/200x60__a15-pending-send-card`) and looks like 120; the lens three-column layout with data at 200 was not.

## Extra captures taken

`ovl-apprentice/`: `120x40__a15-help-from-window`, `120x40__a15-help-apprentice-keys-elsewhere`, `120x40__a15-space-menu-from-window-off`, `120x40__a15-example-start-unavailable`, `120x40__a15-example-unavailable-retry-hints`, `80x24__a15-example-unavailable`, `120x40__a15-tier1-hints-after-toast`, `120x40__a15-tier1-closed-chip`, `80x24__a15-tier1-hints`, `{80x24,120x40,200x60}__a15-note-card`, `120x40__a15-palette-tier2`, `{80x24,120x40,200x60}__a15-pending-send-card`, `80x24__a15-pending-send-card-pgdn`, `120x40__a15-esc-hide-denied-toast`, `120x40__a15-halted-with-cards`.
`dlg-apprentice/` (new folder): `120x40__a15-view-request`, `{80x24,120x40}__a15-leaving-denies`.
`apprentice-lens/`: `80x24__a15-inbox-pending-send`, `80x24__a15-inbox-pending-send-opened`, `120x40__a15-inbox-pending-send`, `120x40__a15-inbox-hostile-note-refusal`, `120x40__a15-refusal-detail`, `120x40__a15-hostile-note-detail`, `120x40__a15-{thread,activity,cage,memory}-data`.

How the cards were made: a 40-line JSON-RPC client in the session scratchpad spoke to 127.0.0.1:8072 (`add_note`; at Tier 2 one `POST` to my own loopback origin on 23702, held and then denied, and one `GET` to 127.0.0.2 that the cage dropped). Nothing was approved or sent. Instances `a15-ex` and `a15-t` are stopped; 8072 and 23701–23702 are free.
