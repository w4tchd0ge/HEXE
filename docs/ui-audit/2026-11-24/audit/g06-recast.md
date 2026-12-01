# Audit g06: Recast (inventory §19 group 6)

Auditor tag `a06`. Binary `hexe-before` 0.2.0, lens shell. Standard: hyperskills TUI design skill.
Paths are relative to `crates/hexe-tui/src/` unless they start with `captures/` or `hexe-core/`.
Captures are under `captures/before/`. Live runs: `a06-ex` (`--example`) and `a06-h` (`--temp`,
proxy 127.0.0.1:23250, hostile origin 127.0.0.1:23251); both stopped.

## Summary

1. Recast fits the skill's "Sidebar, editor, results" row: request editor, response viewer, attempts kept per item, the draft survives history navigation, focus and help are correct. The base is good.
2. The weak spots are all about **operation state**: a cancelled cast leaves no trace, a pending cast shows no elapsed time, the current attempt is marked by one underlined digit, and typing into an older attempt silently replaces an existing draft.
3. At 80x24 the two panes stay side by side at 38 cells each; the same screen stacked (one key) reads far better. This is a deliberate threshold, so it is an owner decision.
4. `Alt+.`/`Alt+,` past the ends of the tab strip leave Recast for another tool that is not visible under the lens.
5. 20 findings: 0 blocker, 5 major, 10 minor, 5 polish; 16 fix now, 4 owner decision. Two reports from earlier passes were **not** reproducible (action bar clipped at 120 columns; paste dialog unreachable), see "Contradictions".

## Works well, leave alone

- Draft handling across history: edit, `Alt+←` to an older attempt, `Alt+→` back, and the draft and its caret are intact (live; `recast-attempts/120x40__history-prev`).
- The attempts strip is clickable per attempt and on `draft`; the target slot is clickable; tabs are clickable. Keyboard and mouse both reach every one of these (live).
- Pasting a curl command into an empty request with the terminal's paste turns it into a request, sets the target and says `✓ Pasted curl command · Ctrl+Space casts it`; nothing is sent (`dlg-recast-paste/120x40__a06-bracketed-paste-curl`).
- `Ctrl+Space` with no target does not send: it toasts `Set the target first · Enter sets it` and opens the target field prefilled with `https://`.
- The action bar gives way by rank and keeps `[ Cast ]` at every size; `[ Cancel ]` replaces `[ Cast ]` while sending; `[ Follow redirect ]` appears only after a 3xx (`recast/80x24__redirect-302`).
- Sending state is on three surfaces with a glyph and text: tab `↻`, strip `2 ↻`, pane title `↻ Sending · Esc cancels`, plus the centred `Sending… / Esc cancels`.
- Failure state has a glyph and text everywhere: tab `✗`, strip `1 ✗`, title `✗ Failed · 0 ms`, bold headline `Request failed` (`recast/120x40__error-reset`).
- Help lists the Recast group first under `Here: global > recast > editor` with every tab, history, target and group action.
- `Close tab?` follows the shared destructive recipe (target `Recast #5 has unsent edits`, title, `Ctrl+W or Y closes it · Esc keeps it`, Cancel last) at all three sizes.
- The `Paste as new tab` dialog names the terminal's own paste keys and has a single `[ Cancel ]`.
- Hostile responses: escapes shown as `\x1b[…` text, binary bodies switch to a hex view with the status text `Binary body · hex view`, no OSC in any `recast/*hostile*.ansi`.
- The split toggle (`Ctrl+Shift+F11`) arrives under tmux and stacks the panes cleanly at 80x24.

## Contradictions with earlier passes

- **J1-e "action bar clips its last button at 120 columns (`[ + New `)"**: not reproducible. Every `recast/120x40__*.txt` row 2 ends in `[ + New ]` at cell 119 (measured by cell width, including `120x40__redirect-302` with `[ Follow redirect ]`); the same live, with 1, 3 and 13 tabs. At 200x60 the row is 199 cells and complete. A byte-based `cut` of the capture reproduces the clipped look (`…` in `[ Group… ]` is 3 bytes), which is probably what happened.
- **capD "paste-as-tab dialog never opened"**: `dlg-recast-paste/120x40__open.txt` and `80x24__open.txt` show the dialog (`Paste as new tab` / `Paste a curl command or raw request now`).
- conventions.md §1.7 says the Recast target error follows the form rule; it does not (RECAST-11).

## Findings

### RECAST-01  A cancelled cast leaves no trace and looks like a request that was never sent
- Severity: major
- Screen: recast, recast-attempts   Sizes: all
- Evidence: `captures/before/recast/120x40__a06-cancelled-after-failed.txt` (and `120x40__cancelled.txt`). Before `Esc`: `attempts 1 ✗  2 ↻  draft`. After:
  ```
   Recast  1 GET /hang  to http://127.0.0.1:23251                              attempts 1 ✗  draft
  │                      No response yet
  │            Appears after you send the request
   Recast │ Intercept off                                          Cancelled · GET /hang
  ```
  Attempt 2 is gone from the strip; after the 4 s toast nothing says a request went out. The request had reached the server (`/hang` answers headers, then stalls). `tools/recast.rs:752` (`cancel_send`), `:810` (toast), `tools/recast/render.rs:1602-1606` (falls through to `No response yet`).
- Skill: State and Async Work › "A cancelled write may already have reached the server: distinguish cancelled waiting from confirmed rollback"; Input, Focus, and Editing › "a disappearing toast cannot be the only record".
- Change: a cancelled cast stays as an attempt (`2 ■`, the glyph conventions §1.9 already uses for cancelled) and the response pane reads `Cancelled after 6.2 s` / `The request may have reached the server` / the key to cast again.
- Acceptance: cast `/hang`, wait 2 s, `Esc`, wait 10 s: row 1 shows `attempts 1 ✗  2 ■`, the response pane holds a `Cancelled` headline, and `Alt+←`/`Alt+→` can return to it.
- Bucket: fix now
- Files: `tools/recast.rs`, `tools/recast/render.rs`
- Verified by: live run

### RECAST-02  Typing into an older attempt silently replaces the unsent draft
- Severity: major
- Screen: recast, recast-attempts   Sizes: all
- Evidence: live, `captures/before/recast-attempts/120x40__a06-draft-lost-after-edit-old-attempt.txt`. Draft was `GET /search?… HTTP/1.1X` (strip `1 200  2 200  3 200  draft`). `Alt+←` (attempt 3 shown), type `Z`: tab title becomes `1 ZGET /search •`, strip unchanged. `Ctrl+Z`, then `Alt+→` ×3:
  ```
    1 GET /search?q=hexe&sort=name&page=1 HTTP/1.1            │  1 HTTP/1.1 200 OK
   Recast │ Intercept off                                       This is the newest request
  ```
  The `X` draft is gone; no toast, no confirm, undo does not bring it back. The strip said `draft` before and after, so nothing showed that it now meant a different draft. `tools/recast.rs:325` (draft "forked from" an entry by editing it), `:2847-2856` (a `draft (from 3/7)` label exists but the lens strip never shows it; `tools/recast/render.rs:567` prints plain `draft`).
- Skill: Choose the Layout from the Work › "Keep editing state when switching panels"; Input, Focus, and Editing › Destructive action.
- Change: unsent edits are never dropped without the user seeing it.
- Acceptance: with a draft present, show attempt 1 and type one character: either the old draft is still reachable, or a visible prompt/notice names what was replaced and one key restores it.
- Bucket: needs owner decision. Options: (a) an older attempt is read-only while a draft exists; a toast names the key that starts a new draft from it (replacing asks first); (b) keep the fork, but keep the replaced draft on the undo stack and toast `Draft replaced · Ctrl+Z brings it back`, and show `draft (from 1/3)` in the strip; (c) keep both as two drafts. Recommend (b): smallest change, nothing lost.
- Files: `tools/recast.rs`, `tools/recast/render.rs`
- Verified by: live run

### RECAST-03  At 80 columns request and response stay side by side at 38 cells each
- Severity: major
- Screen: recast   Sizes: 80x24
- Evidence: `captures/before/recast/80x24__after-response.txt`:
  ```
  ━ ▸ Request · 157 B ━━ brief  raw  hex ━│─ Response · 1,551 B ──── raw  render ─
    3 User-Agent: Mozilla/5.0 (X11; Linux │  3 Date: Wed, 18 Nov 2026 13:46:10 GMT
      x86_64) Firefox/131.0               │  4 Content-Type: text/css
  ```
  33 text cells per pane: every header wraps, the hex view shows 8 of 16 bytes and no ASCII column (`80x24__hostile-binary-focus-response.txt`: `00000000  89 50 4e 47 0d 0a 1a 0a ›`), the failed-cast reason wraps to 5 lines (`80x24__error-refused-target.txt`). Stacked by `Ctrl+Shift+F11` the same screen shows whole lines: `captures/before/recast/80x24__a06-split-toggled-stacked.txt`. Cause: `tools/mod.rs:79` `STACK_BELOW = 80` (stack only under 80), `tools/recast.rs:23`. The rest of the lens shell switches to one column under 100 (`shell/levels.rs:22-24`).
- Skill: Responsive Behavior ("Use constraints and content priorities"; "Test narrow, ordinary, and wide layouts").
- Change: on an 80-column terminal Recast opens with the request above the response; the user's saved `[layout.recast]` still wins.
- Acceptance: fresh config, 80x24, open a Recast item: `Request` and `Response` titles are on different rows and line 3 of the request is not wrapped.
- Bucket: needs owner decision. Options: (a) stack under 100 columns, the lens shell's own one-column threshold; (b) stack at exactly 80 too (`<=`); (c) keep and add the split toggle to the 80-column footer. Recommend (a).
- Files: `tools/mod.rs`, `tools/recast.rs`, `tools/recast/render.rs`
- Verified by: capture + live run

### RECAST-04  `Alt+.` on the last tab and `Alt+,` on the first leave Recast for another tool
- Severity: major
- Screen: recast-tabs   Sizes: all
- Evidence: live. One tab, `Alt+.`: screen becomes `Ritual  + New tab`. `Alt+,` on tab 1: `Traffic  proxy · …`. With 13 tabs, holding `Alt+,` one press too many ended on `Dashboard › Tasks`. The footer names the key `M-. next tab` in the same state (`recast/120x40__after-response.txt` last row). `tools/recast.rs:2629-2630` (`Handled::Instead(Action::TabNext)`), `app.rs:3718-3719` (next tool in the classic tool order, which the lens shell does not draw).
- Skill: Input, Focus, and Editing › "Show a short footer for currently available actions" (the hint is untrue at the ends); Choose the Layout from the Work › stable roles.
- Change: under the lens shell the tab keys stay inside Recast.
- Acceptance: lens shell, last tab, `Alt+.`: still in Recast (first tab selected, or a toast `This is the last tab`); never another tool.
- Bucket: needs owner decision (changes what a binding does; Ritual shares it). Options: (a) wrap inside the tool; (b) stop with a toast, as attempts history does (`This is the newest request`); (c) keep for the classic shell only, (a) or (b) under the lens. Recommend (c) with (b).
- Files: `tools/recast.rs`, `tools/ritual/mod.rs`, `app.rs`
- Verified by: live run

### RECAST-05  A pending cast shows no elapsed time
- Severity: major
- Screen: recast   Sizes: all
- Evidence: `captures/before/recast/120x40__a06-pending-6s.txt`, identical at 1.5 s and 6.5 s:
  ```
  ━ ▸ Request · 45 B ━━━ brief  raw  hex ━│─ Response ───────── ↻ Sending · Esc cancels ─
  │                         Sending…
  │                        Esc cancels
  ```
  `tools/recast/render.rs:1304-1315` (`sending_label`), `:1579-1583`. The render view already prints `Rendering with <name>… Ns` (`render_view/draw.rs:340`).
- Skill: State and Async Work (operation state explicit); app-patterns › Live Data ("Decorative activity is not evidence that the underlying request … remains healthy").
- Change: the response title and the centred text count seconds (`↻ Sending · 6 s · Esc cancels`), so a slow target and a stuck one can be told apart, and the user knows how long the timeout still is if one is set.
- Acceptance: cast `/hang`; captures at 2 s and 6 s differ in the number shown.
- Bucket: fix now
- Files: `tools/recast/render.rs`, `tools/recast.rs`
- Verified by: live run

### RECAST-06  The attempt being shown is marked only by an underline on its number
- Severity: minor
- Screen: recast-attempts   Sizes: all
- Evidence: `captures/before/recast-attempts/120x40__history-prev.txt` row 1 reads `attempts 1 200  2 200  3 200` whichever attempt is shown. Live `.ansi` after `Alt+←`: `attempts  1 [1m200  [1;4m2[0m [1m200   3 [1m200`: the only difference is SGR 4 on one digit. `draft` is amber whether it is shown or not. `tools/recast/render.rs:532-580`.
- Skill: Visual Hierarchy and Accessibility › "Pair status colors with text or shape"; Responsive Behavior › keep the selected item visible.
- Change: the shown attempt is unmistakable: the same selection background the active view chip uses, over number and status together, and the response title says which one it is (`Response · attempt 2 of 3 · 200 OK · …`).
- Acceptance: `Alt+←` once on a 3-attempt tab: the plain-text capture alone tells which attempt is shown (title text), and the `.ansi` shows a background on `2 200`.
- Bucket: fix now
- Files: `tools/recast/render.rs`
- Verified by: live run

### RECAST-07  A failed cast shows raw library and OS error text
- Severity: minor
- Screen: recast   Sizes: all
- Evidence: `captures/before/recast/120x40__error-reset.txt`:
  ```
  │                      Request failed
  │    i/o error: Connection reset by peer (os error 104)
  │              Check the target and send again
  ```
  and `120x40__error-refused-target.txt`: `connection refused by policy: 127.0.0.1: the example project reaches only the demo shop (unavailable in the example project for anything else)`. `tools/recast/render.rs:1592-1600` prints the error string as is; `hexe-core/src/net/mod.rs:223`, `net/h1.rs:62` (`"i/o error: {0}"`).
- Skill: Visual Hierarchy and Accessibility (meaningful labels); conventions §5 "Long error strings are shown verbatim".
- Change: a sentence in the user's terms first (`The server closed the connection before answering`, `Nothing is listening on 127.0.0.1:1`, `The example project only reaches the demo shop`), the raw detail after it in muted text, and a next step that fits the cause (not always `Check the target`).
- Acceptance: cast `/reset`: line 2 of the error does not start with `i/o error:` and contains no `os error`; the raw text may follow as a muted third line.
- Bucket: fix now
- Files: `tools/recast/render.rs` (a mapping from the engine's error kind), possibly `hexe-core/src/net/mod.rs` for a kind accessor
- Verified by: capture + live run

### RECAST-08  The tab strip hides most tabs while cells stay empty, and never says how many are hidden
- Severity: minor
- Screen: recast-tabs   Sizes: 80x24, 120x40
- Evidence: `captures/before/recast-tabs/120x40__a06-13-tabs-first-active.txt` row 1 (13 tabs open):
  ```
   Recast    1 GET /search?q=hexe&s… •  › to http://127.0.0.1:9001                    attempts 1 200  2 200  3 200  draft
  ```
  one tab drawn, 20 blank cells before `attempts`. `120x40__a06-13-tabs.txt`: `‹  11 DELETE …  12 GET /favicon.ico  13 GET /api/v1/orders    to http://…` then 35 blank cells. `80x24__a06-13-tabs.txt`: `‹  13 GET /api/v1/orders`. `‹`/`›` carry no count, while the attempts strip on the same row says `‹ 2 more`. `tools/recast/render.rs:441-530`.
- Skill: Responsive Behavior; Visual Hierarchy (labels).
- Change: the strip uses the free cells for more tabs, and the scroll marks carry counts (`‹ 10`, `3 ›`), so the user knows 13 items exist.
- Acceptance: 13 tabs, tab 1 active, 120x40: at least 3 tab labels on row 1 and a number next to `›`.
- Bucket: fix now
- Files: `tools/recast/render.rs`, `shell/context_line.rs` (fit)
- Verified by: live run

### RECAST-09  Footer hints: history names only the forward key, the target field has no `Enter`, and 80 columns lose history and tabs
- Severity: minor
- Screen: recast, recast-target, recast-attempts   Sizes: all (third point: 80x24)
- Evidence: `recast/120x40__after-response.txt` last row `^Space cast · ^G go to · F8 mode · M-Sh-. history · M-. next tab · ^P palette · M-; menu`: `M-Sh-.` is "next request in history", which on a fresh response only toasts `This is the newest request`; going **back** (the useful direction) is not named (`tools/recast.rs:248`). Target field open (live, `recast-target/120x40__focus-target-edit.txt`): `Recast › Target │ … Esc cancel · ^G go to · F8 mode · ^Q quit · ^P palette · M-; menu`, no `Enter set`; the `Enter sets · Esc cancels` text exists only in the classic bar (`tools/recast/render.rs:700`). 80x24: `^Space cast · ^P palette · M-; menu` only.
- Skill: Input, Focus, and Editing › "Show a short footer for currently available actions".
- Change: the hint reads as a pair for the existing bindings (`M-← M-→ attempts`), is dropped or dimmed when there is one attempt or none; the target field's footer leads with `Enter set · Esc cancel`.
- Acceptance: `Ctrl+L`: last row contains `Enter set`. After the first cast the last row names a key that goes back; before any cast it names none.
- Bucket: fix now
- Files: `tools/recast.rs` (hint tables `:248-284`), `tools/recast/input.rs`
- Verified by: live run

### RECAST-10  Target errors are toasts only, and the open field gives no sign of the error
- Severity: minor
- Screen: recast-target   Sizes: all
- Evidence: live. `Ctrl+L`, `not a url`, `Enter`:
  ```
   Recast ‹ … 13 GET /api/v1/orders    to not a url
   Recast │ Intercept off                                 ! Not a host and port: not a url
  ```
  also `! Targets are http:// or https://` and `! Enter a target like https://example.com`. The field stays open (good) but looks exactly as before; after 6 s the reason is gone, and the status row's left drops `› Target` while the toast is up. A pasted curl command lands in the field as `to https://curl -X POST http://…`. `tools/recast/input.rs:395`, `tools/recast.rs:1080-1103`.
- Skill: Input, Focus, and Editing › "Durable errors need a retrievable location"; conventions §1.7 (form errors sit at the form in `danger`).
- Change: the reason is drawn next to the field in the error colour with a `!` and stays until the text changes; pasting something that parses as a curl command or URL with a path into the field offers the same handling the editor has, or at least says `That is a curl command · paste it into the request`.
- Acceptance: the three inputs above: row 1 shows the reason beside the field 10 s later; typing one character removes it.
- Bucket: fix now
- Files: `tools/recast/render.rs` (`:494`), `tools/recast/input.rs`, `tools/recast.rs`
- Verified by: live run

### RECAST-11  The first-visit tour box draws its pointer inside its own title (`To▲r · Recast`)
- Severity: minor
- Screen: recast (tour box over it)   Sizes: 120x40 seen; any size where the anchor is left of the box
- Evidence: `captures/before/recast/120x40__tour-box-first-visit.txt` row 3 `━┏ To▲r · Recast ━━━…┓sponse ───`; reproduced live. `ui/live.rs:543` clamps the tail's column to `rect.x + 2 ..`, which is inside the title when the anchor (`[ Cast ]`, columns 1–8) is at the left edge; `:545` writes `▲` there. The box also covers the focused request pane and its title (CONV-18 covers the key pass-through).
- Skill: Rendering and Terminal Lifecycle (no wrong cells); Visual Hierarchy.
- Change: the title reads `Tour · Recast`; the pointer sits on a border cell that holds no title text, or is left out when it cannot.
- Acceptance: fresh example project, `Ctrl+R` on a row, `Alt+Shift+R`: row 3 contains `Tour · Recast`.
- Bucket: fix now
- Files: `ui/live.rs`
- Verified by: live run

### RECAST-12  `[ Cast ]` and `[ Group… ]` look available when they cannot act
- Severity: minor
- Screen: recast-action-bar   Sizes: all
- Evidence: `captures/before/recast-action-bar/120x40__empty-no-tab.txt` (no item at all) and `recast/80x24__empty-new-tab.txt` (`to not set · Ctrl+L or click to set it`) both draw ` [ Cast ]   …   [ Group… ]  [ Cast Settings ]  [ + New ]` as in the ready state; the status row of the first names only `^N new tab`. `tools/recast/bar.rs:133-346`.
- Skill: Input, Focus, and Editing (footer and controls show what is available now); CONV-16 local fix ("a control that cannot act now is `text_disabled`"), CONV-17.
- Change: with no item, `[ Cast ]`, `[ Group… ]` and `[ Cast Settings ]` are drawn disabled and `[ + New ]` is the highlighted one; with no target, `[ Cast ]` is disabled-looking but still opens the target field when pressed, as now.
- Acceptance: `.ansi` of the empty-no-tab state: `[ Cast ]` uses the disabled colour, `[ + New ]` the accent.
- Bucket: fix now
- Files: `tools/recast/bar.rs`
- Verified by: capture

### RECAST-13  With a draft in the editor the response pane does not say which attempt it belongs to
- Severity: minor
- Screen: recast   Sizes: all
- Evidence: live, after three casts and one typed character: `━ ▸ Request · 288 B · auto length ━━━│─ Response · 890 B ─── raw  render ─` with strip `1 200  2 200  3 200  draft`. The request shown was never sent; the response is attempt 3's; the only cue is that `· 1 ms` left the title. J1-b's wrong diff (request vs response of different things) follows from the same gap. `tools/recast/render.rs:1344` (`status_line`).
- Skill: State and Async Work › "Async request completion overwrites newer state / correlate result identity with current view".
- Change: the title says `Response · attempt 3 of 3 · not for this draft` (short form at 80 columns: `Response · of attempt 3`).
- Acceptance: cast, type one character: the response title names the attempt.
- Bucket: fix now
- Files: `tools/recast/render.rs`
- Verified by: live run

### RECAST-14  Tab menu: a cut label and a reason that does not fit the tab
- Severity: minor
- Screen: recast-tabs   Sizes: all
- Evidence: `captures/before/recast-tabs/120x40__menu-data-tab.txt`: `Restore automatic tit…  not named by the Apprentice` in a 54-cell menu (also at 200x60); capD saw the same reason on a tab the user had renamed. `tools/recast.rs:990`.
- Skill: Visual Hierarchy (meaningful labels); CONV-04, CONV-17.
- Change: the label is whole (`Restore automatic title`), and the reason says why in the user's terms: `title is automatic` on an untouched tab; on a user-renamed tab the row is available and puts the request line back.
- Acceptance: `F2`, type `x`, `Enter`, right-click the tab: the row is enabled; choosing it shows `GET /…` again.
- Bucket: fix now
- Files: `tools/recast.rs` (`:979-1000`)
- Verified by: capture

### RECAST-15  The template feature is described with a classic name and cannot be found from Recast
- Severity: minor
- Screen: recast-template   Sizes: all
- Evidence: `captures/before/recast-template/120x40__menu-alt-t.txt` last row: `Only for tabs opened from a URL · Target sends them`. "Target" is the classic tool name (the lens says Map), and nothing in Recast says how to get such a tab. Help lists `Change request template · Alt+T` for every tab.
- Skill: Visual Hierarchy (labels); CONV-10, CONV-11.
- Change: the toast names the lens place and the action (`Only for items opened from a URL · Map › send example request makes one`), within the 44-cell budget.
- Acceptance: `Alt+T` on a Traffic-sourced item: the toast contains `Map`, not `Target`.
- Bucket: fix now
- Files: `tools/recast/template.rs`, `tools/recast.rs`
- Verified by: capture

### RECAST-16  Sizes and times do not use the app's units
- Severity: polish
- Screen: recast   Sizes: all
- Evidence: `recast/120x40__after-response.txt` `Response · 1,551 B · 1 ms`; `80x24__hostile-long-focus-response.txt` `Response · 25,124 B`; `120x40__after-slow.txt` `Response · 113 B · 6001 ms`. Traffic shows the same body as `1.5 KiB`. `tools/recast/render.rs:1344`.
- Skill: app-patterns › Live Data (stable units); CONV-13 local fix.
- Change: `1.5 KiB`, `24.5 KiB`, `6.0 s` in the response and request titles.
- Acceptance: cast `/slow`: title reads `· 6.0 s`.
- Bucket: fix now
- Files: `tools/recast/render.rs`
- Verified by: capture

### RECAST-17  `Rename tab` puts its help between the field and the buttons in a different order from every shared dialog
- Severity: polish
- Screen: dlg-recast-rename   Sizes: all
- Evidence: `captures/before/dlg-recast-rename/120x40__open.txt`:
  ```
  ┃  GET /api/v1/users/42                                        ┃
  ┃                  Enter renames · Esc cancels                 ┃
  ┃            Leave it empty to use the request line            ┃
  ┃                   [ Rename ]   [ Cancel ]                    ┃
  ```
  The field has no label and no frame in the text capture; the key line is above the explanation. `tools/recast/render.rs:1656-1700`.
- Skill: Input, Focus, and Editing › Modal dialog; CONV-24 local fix (key line directly above the buttons).
- Change: order: field (visibly a field), `Leave it empty to use the request line`, key line, buttons.
- Acceptance: `F2`: the row above the buttons is `Enter renames · Esc cancels`.
- Bucket: fix now
- Files: `tools/recast/render.rs`
- Verified by: capture

### RECAST-18  The empty state names no key for pasting
- Severity: polish
- Screen: recast   Sizes: all
- Evidence: `captures/before/recast/120x40__empty-no-tab.txt`: `No request yet / Ctrl+R on any message sends it here / Or paste a request or curl command`. Pasting works with the terminal's paste (see "works well") and through `Recast: Paste as new Recast tab` in the palette; neither is named. `tools/recast.rs:224-241`.
- Skill: Input, Focus, and Editing (discoverable actions); CONV-10 local fix.
- Change: the third line reads `Or paste a request or curl command with your terminal's paste`; `Ctrl+N` (shown in the footer) is named as the way to an empty item.
- Acceptance: the empty state's lines each name a key or the terminal's paste.
- Bucket: fix now
- Files: `tools/recast.rs`
- Verified by: capture + live run

### RECAST-19  `Response !` has no explanation
- Severity: polish
- Screen: recast   Sizes: all
- Evidence: `captures/before/recast/120x40__hostile-binary.txt`: `─ Response ! · 4,204 B · 1 ms ───`; with the pane focused the `!` is replaced by `200 OK` and the status row says `Binary body · hex view`.
- Skill: Visual Hierarchy › "Pair status … with text"; CONV-19 local fix.
- Change: the mark carries its word when there is room (`Response · binary`, `Response · has escapes`), `!` alone only at 80 columns, and the status-row text is shown whenever the tab is active, not only when the response is focused.
- Acceptance: cast `/binary`, request focused, 120x40: the title or the status row contains `binary`.
- Bucket: fix now
- Files: `tools/recast/render.rs`
- Verified by: capture

### RECAST-20  `Send to Recast` inside Recast, and a 28-row pane menu
- Severity: polish
- Screen: recast-menu   Sizes: all (80x24: the menu fills the screen and pages, `▾ 7 more`)
- Evidence: `captures/before/recast-menu/80x24__with-data.txt`: `Send to Recast  Ctrl+R` as the first row of the second section, in the Recast request menu; `Duplicate tab` is the tab menu's name for the same result. Three rows read `nothing selected`.
- Skill: Input, Focus, and Editing (currently available actions); app-patterns › "Compose only what the task needs".
- Change: in Recast the row reads `Duplicate as new item` (same action and chord); rows that need a selection fold into the `Selection ▸` submenu when nothing is selected.
- Acceptance: `Alt+M` in the Recast request at 80x24 with nothing selected: no `▾ N more` on the border.
- Bucket: needs owner decision (shared editor menu: removes rows on every message editor). Options: (a) relabel only in Recast; (b) relabel and fold selection-only rows everywhere; (c) leave. Recommend (a) now.
- Files: `tools/recast.rs` (`:1924`), `menu.rs`
- Verified by: capture

## First-time legibility and pivot path

- "Recast" itself is not explained on the screen after the tour box is gone; `[ Cast ]`, `attempts`, `to <target>` and the two titled panes make the purpose clear enough. The tour text (`[ Cast ] sends only when you press it. Every cast is kept as an attempt on the top line`) is good; it is hidden behind RECAST-11 and CONV-18.
- Pivot path: Traffic row → `Ctrl+R` → `Alt+Shift+R` → `Ctrl+Space` = 3 keys to a sent request, no copy-paste. The `✓ Sent to Recast #N · Alt+Shift+R shows it` toast is still on the status row for about 4 s after arriving in Recast and hides the hints there (J1-d, shell).

## Noticed, left alone

- Hex view in a pane under about 76 cells cuts each row with `›`, the ASCII column is never visible and `End` does not scroll sideways (`recast/120x40__hostile-binary.txt`, live caret `262:9` with unchanged view): editor widget group; RECAST-03 makes it worse at 80.
- `/long`: a 5 000-character header value wraps over hundreds of rows with no position cue; `Alt+Z` (no wrap) helps but is named only in a tip (`recast/80x24__hostile-long-focus-response.txt`): editor widget group, CONV-14.
- Rail bench at 200x60 cuts titles to 14 cells so three items read `GET /api/v1/u…` (`recast-tabs/200x60__a06-13-tabs.txt`): shell rail group.
- A tip strip at 80x24 takes 3 of 21 body rows in Recast (`recast/80x24__hostile-long-focus-response.txt`): CONV-18 / tips.
- `Tab` after `Alt+,` did not move focus to the response once in the hostile instance (not retried).
- Traffic context line shows a bare `20` at 120 columns: CONV-12.

## Could not verify

- `recast-template` notice row and picker (needs an item opened from a Map URL; not reached, same as capD).
- `Close N other tabs?`, the `Cancelling…` state (too brief), `recast-classic` (classic shell, skipped as told).
- Whether a cancelled cast is written to Traffic › all (the log showed a `/hang ERR` row I could not attribute for certain).
- NO_COLOR and 16-colour rendering of the attempts strip and the action bar (not run; conventions §1.2 covers the pane focus).
- `Ctrl+Shift+,`/`.` and `Ctrl+.`/`,` (kitty chords, not deliverable under tmux); the Alt forms were used.
- Real pointer hover on the bar buttons.

## Extra captures taken

- `captures/before/recast/80x24__a06-split-toggled-stacked`
- `captures/before/recast/120x40__a06-pending-6s`
- `captures/before/recast/120x40__a06-cancelled-after-failed`
- `captures/before/recast/120x40__a06-long-nowrap`
- `captures/before/recast/120x40__a06-cancelled-cast-in-log` (Traffic with a column menu open by accident; of little use)
- `captures/before/recast-tabs/{120x40,80x24,200x60}__a06-13-tabs`, `120x40__a06-13-tabs-first-active`
- `captures/before/recast-target/80x24__a06-edit-long`
- `captures/before/recast-attempts/120x40__a06-draft-lost-after-edit-old-attempt`
- `captures/before/dlg-recast-paste/120x40__a06-bracketed-paste-curl`
