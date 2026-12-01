# g07: Recast groups and Cast Settings (audit pass 2, tag `a07`)

Screens: `recast-group`, `dlg-recast-group`, `dlg-recast-group-confirm`, `dlg-recast-follow`, `cast-settings`, `dlg-cast-edit-decoded`, `dlg-cast-transmute`.
Paths are relative to `crates/hexe-tui/src/` unless they start with `captures/` (= `captures/before/`) or `hexe-core/`.

## Summary

1. Both features work at 80x24, 120x40 and 200x60 with no broken layout; no blocker. 22 findings: 4 major, 15 minor, 3 polish.
2. The biggest gap is the group send: `Shift+F5` / `[ Cast group ]` sends every member at once (a `POST /login` included) with no statement of what will be sent and no summary of what came back; the send mode that decides this is not on screen at 80 or 120 columns.
3. The two Recast-drawn dialog families (Group, Transmute) have keys that are shown nowhere: `Enter` on the group's `Mode … ▾` field commits the dialog, and the Transmute picker never names the key that applies (`Alt+Enter`).
4. Cast Settings is legible once focused (help lists every key under "Here"), but its footer advertises `e`/`t` where they only refuse and omits the view keys, `y` and `Esc back`.
5. Three reported oddities are **not** defects: the chip's `▾` opens its menu when the click lands on the chip (cells 28–51 at 120 columns; one cell to the right is outside); `Follow redirect?` exists and appears for a hop to another host or an internal name, a same-host hop is followed on the button press by design; Cast Settings never covered the response at 80x24 or even 80x18. This contradicts `conventions.md` CONV-17 and CONV-22 where they list "click on the group chip `▾`" as silent / mouse-only (the menu is also `Recast: Group send mode…` in the palette), and capD's "options rows are mouse only" (`4`, `Down`, `Enter` toggles them).

## Works well, leave alone

- `Follow redirect?` (`captures/dlg-recast-follow/120x40__other-host-confirm.txt`): target, reason, `Nothing is sent unless you follow.`, Cancel default, `Y follows it · Esc sends nothing`; `Enter` keeps (checked live). Status row `Recast › Follow redirect?`.
- `Delete group?` states the consequence that matters (`2 items stay open.`) and follows the shared destructive recipe.
- The Add dialog's `Nothing is sent.` beside `[ Add ]`, and the toast `✓ Added to Group 1 · nothing sent`.
- The Edit dialog lists each member with `in scope` before anything is sent, and fits 80x24 (`captures/dlg-recast-group/80x24__edit.txt`).
- The chip's mode menu: the current mode ticked, `Group…` with its chord, the cursor skips the note rows.
- Bench menu at 200 columns (`captures/recast-group/200x60__bench-group-menu.txt`): every group verb, each the same action as its key; all of them are also palette rows.
- Cast Settings in the help overlay: `Here: global > recast > cast_settings` with all 15 bindings first (`captures/cast-settings/120x40__help-from-pane.txt`).
- Cast Settings refusals are never silent: `Select bytes first · Cast Settings decodes them`, `Select bytes first · Transmute… changes them`.
- The selection view: `as sent` / `url-decode` / what remains, `param.value q` taxonomy label, `Points 8  F9 reveals them` as a pivot to Insertion.
- Focus: heavy rule and `▸` on the pane title; `Esc` returns to the message; the pane keeps its view across resize. Modal backdrop is dimmed and the focused dialog button is filled, bold and underlined (`captures/dlg-recast-group/120x40__edit-button-focused.ansi`).
- Hostile content: Cast Settings values go through `selection::escape_display` (`tools/cast_settings/mod.rs:832,1048,1457`); capD's hostile captures show no leak.
- `Edit decoded`: shows the round trip (`encodes back through url-decode ↔ url-encode-key`) and the exact replacement before applying.

## Findings

### GROUP-01  A group send states neither its target set nor its consequence before it goes
- Severity: major
- Screen: recast-group   Sizes: all
- Evidence: `captures/recast-group/120x40__cast-group-sent-no-confirm.txt` (taken right after `Shift+F5` on a group of `POST /login` and `GET /`):
  ```
   Recast  1 POST /login  2 GET /api/v1/users/42  3 GET /  to http://127.0.0.1:9005                        attempts 1 200
   [ Cast ]  [ Cast group ]  group Group 1 · 2 of 2 ▾                            [ Group… ]  [ Cast Settings ]  [ + New ]
  ```
  Both requests were sent (tab 1 then showed `attempts 1 302  2 302`). `tools/recast/group.rs:742-832`: a dialog is built only when a member is out of scope (`:798-803`); otherwise `engine.send_group` runs at once. With mode `one request` the same button sends only the shown item (`:782-786`), and nothing on the button says which.
- Skill: app-patterns.md › Compose Only What the Task Needs ("Operate resources: … Batch operations with a reviewed target set"); Input, Focus, and Editing › Destructive action ("Show the exact target and consequence").
- Change: before a group send the user can read what will go: how many requests, to which host(s), in which mode, and whether any is not a GET/HEAD.
- Acceptance: group of `POST /login` + `GET /`, press `Shift+F5`: before any attempt is recorded the screen names `2 requests`, `127.0.0.1:<port>`, the mode and `1 POST`.
- Bucket: needs owner decision. Options: (a) a one-line preview on the bar next to the chip, always visible (`2 requests · sequence · 1 POST`), no extra key press; (b) a review sheet (member list, mode, `Enter casts · Esc sends nothing`) when a member has a non-safe method or the mode is a race, none for an all-GET sequence; (c) a review sheet always. Recommend (a) now and (b); (c) costs a key on the repeated action.
- Files: `tools/recast/group.rs`, `tools/recast/bar.rs`
- Verified by: live run (`a07-ex`) and capture

### GROUP-02  After a group send only the shown item tells its result
- Severity: major
- Screen: recast-group   Sizes: 80x24, 120x40 (200x60 has the rail, which shows `✗` only)
- Evidence: same capture; status row afterwards is the ordinary hints (`^Space cast · ^G go to · …`), in the example project a `✓ Practice · done: …` toast. No toast or line gives the outcome; `tools/recast/group.rs:813-822` sets flags only. The other member's `302` was visible only after clicking its tab. `captures/recast-group/80x24__cast-group-result.txt` shows one tab in the strip.
- Skill: State and Async Work ("show its result before accepting a conflicting action"); Choose the Layout from the Work (keep the needed data in view).
- Change: when the group finishes, one line says what happened to each member, and the tab strip or chip shows each member's last status.
- Acceptance: `Shift+F5` on the two-item group: the status row reads e.g. `✓ Cast Group 1 · 2 sent · 302 · 200`; a failed member reads `✗`.
- Bucket: fix now
- Files: `tools/recast/group.rs`, `tools/recast/bar.rs`
- Verified by: live run and capture

### GROUP-03  Group dialog: keys shown nowhere, and `Enter` on `Mode … ▾` commits the dialog
- Severity: major
- Screen: dlg-recast-group   Sizes: all
- Evidence: `captures/dlg-recast-group/120x40__add-mode-focused.txt`:
  ```
  ┃  Add POST /login to   New group… ▾                             ┃
  ┃  Name        Group 1                                           ┃
  ┃▸ Mode        one request ▾                                     ┃
  ┃  Nothing is sent. [ Add ]  [ Cancel ]                          ┃
  ```
  With focus on `Mode`, `Enter` created the group (`✓ Added to Group 1`); `Down` and `j` did nothing; `Space`, `←`, `→` cycle the four modes (`tools/recast/group.rs:1262-1264,1331-1338`). No key line in either state; the Edit state names only `Sh-Up/Sh-Down reorder · Del removes`. `F1` opens no help while the dialog is up (checked live). Hard-coded: `group.rs:1263-1461` (keymap.md §7).
- Skill: Input, Focus, and Editing ("Show a short footer for currently available actions"; Basic navigation); CONV-24, CONV-01 (`Sh-Up/Sh-Down` is the compact form in a dialog body).
- Change: the dialog has a key line above its buttons that names what the keys do in the focused field (`Tab next · Space changes · Enter adds · Esc cancels`), `Mode` no longer looks like a drop-down that `Enter` opens (or `Enter` on it changes the mode), and reorder is spelled `Shift+↑/↓`.
- Acceptance: `Ctrl+F5`, `Tab` `Tab`: the box shows a key line containing `Space` and `Enter adds`; no `Sh-` in the box.
- Bucket: fix now
- Files: `tools/recast/group.rs` (`render_add` `:1785`, `render_edit` `:1958`)
- Verified by: live run and capture

### CAST-01  Transmute picker never names the key that applies
- Severity: major
- Screen: dlg-cast-transmute   Sizes: all
- Evidence: `captures/dlg-cast-transmute/120x40__chain-one-step.txt`:
  ```
  ┃ Content- → Content-   8 B → 8 B                                          ┃
  ┃ [ Apply ]  [ Cancel ]                                                    ┃
  ┃ type to filter · ↑↓ pick · Enter adds · Backspace removes last           ┃
  ```
  After one `Enter` (step added) a second `Enter` does nothing and says nothing (`tools/recast/settings.rs:897-903`, `tools/cast_settings/render.rs:668-674`). `Alt+Enter` applied and closed (checked live); it is only in the help overlay as `Apply the edit`, and the sibling `Edit decoded` dialog says `Enter applies`.
- Skill: Input, Focus, and Editing (footer for currently available actions; Basic navigation).
- Change: the key line names the apply key and the cancel key from the live keymap (`… · Alt+Enter applies · Esc cancels`).
- Acceptance: select bytes, focus Cast Settings, `t`, `Enter`: the last line of the box contains `applies`.
- Bucket: fix now
- Files: `tools/cast_settings/render.rs`
- Verified by: live run and capture

### GROUP-04  The send mode drops off the chip at 120 and 80 columns
- Severity: minor
- Screen: recast-group   Sizes: 80x24, 120x40
- Evidence: `captures/recast-group/120x40__chip-two-members.txt` `group Group 1 · 2 of 2 ▾` followed by 28 blank cells; `80x24__chip-two-members.txt` `group Group 1 ▾`; `200x60__cast-group-result.txt` `group Group 1 · 2 of 2 · sequence, one connection ▾`. `tools/recast/bar.rs:13,90-97`. The same slot carries the warning states (`1 item has no target`, a mode problem; `tools/recast/group.rs:283-293`), so those drop first too (code only for that part).
- Skill: Responsive Behavior ("Use constraints and content priorities").
- Change: at 120 columns the chip keeps a short mode word (`sequence`, `race`, `one`), and a warning state outranks the position.
- Acceptance: 120x40, two-item group: row 2 contains the mode; at 80x24 a group with a target-less item shows the warning, not only the name.
- Bucket: fix now
- Files: `tools/recast/bar.rs`, `tools/recast/group.rs`
- Verified by: capture

### GROUP-05  A group send writes a `Cookie` header into another member's request without saying so
- Severity: minor
- Screen: recast-group   Sizes: all
- Evidence: `captures/cast-settings/80x18__focused-covers-response.txt` (item 2 after the group send; the request was 202 B before):
  ```
  ─ Request · 257 B ──── brief  raw  hex ─│
    6▎Cookie: prefs=eyJ0aGVtZSI6ImxpZ2h0In│
      0=; sid=demo-0003                   │
  ```
  `Cookies shared on` is stated only inside the Edit dialog (`captures/dlg-recast-group/120x40__edit.txt`).
- Skill: Input, Focus, and Editing › Destructive action (consequence); Choose the Layout from the Work ("Keep editing state").
- Change: the result line of GROUP-02 says that cookies were carried over (`· cookies shared`), or the preview of GROUP-01 does.
- Acceptance: after `Shift+F5` the status row mentions cookies when a member's request was changed.
- Bucket: fix now
- Files: `tools/recast/group.rs`
- Verified by: live run and capture

### GROUP-06  Edit dialog: two fields on one row share one cursor mark, and `Tab` starts in the middle
- Severity: minor
- Screen: dlg-recast-group   Sizes: all
- Evidence: live, `Tab` from `Name` twice gives the same text both times: `┃▸ Mode        sequence, one connection ▾    Cookies shared  on  ┃` (focus on Mode, then on Cookies shared). The dialog opens with focus on `Items`; `Name`, the first row, is the 8th `Tab` stop (order seen: Items, item cookies, `+ Capture`, Done, Cancel, Remove, Delete, Name, Mode, Cookies). `tools/recast/group.rs:146` (`EDIT_FIELDS`).
- Skill: Input, Focus, and Editing (discoverable focus movement); Visual Hierarchy and Accessibility (focus that survives monochrome).
- Change: `Cookies shared` gets its own row or its own mark, and `Tab` runs top to bottom.
- Acceptance: `Ctrl+F5` on a member, `Tab` ten times: the `▸` never sits on the same text twice, and moves downward.
- Bucket: fix now
- Files: `tools/recast/group.rs`
- Verified by: live run

### GROUP-07  `Cast group?` cuts its consequence line
- Severity: minor
- Screen: dlg-recast-group-confirm   Sizes: all
- Evidence: `captures/dlg-recast-group-confirm/120x40__cast-out-of-scope.txt`: `┃Nothing is sent unless you cast anyway; only these, as …┃`. Full text `tools/recast/group.rs:1232` (`…only these, as shown.`), which also leaves open whether the in-scope member is sent.
- Skill: Input, Focus, and Editing › Destructive action; CONV-04.
- Change: two short lines that fit: what `Cast anyway` sends (all N items, including the listed ones) and that Cancel sends nothing.
- Acceptance: the dialog at 80x24 has no `…` and names the number of requests `Cast anyway` sends.
- Bucket: fix now
- Files: `tools/recast/group.rs`
- Verified by: capture

### GROUP-08  Mode menu: notes read as rows, mode names are unexplained
- Severity: minor
- Screen: recast-group   Sizes: all
- Evidence: `captures/recast-group/120x40__mode-menu-open.txt`:
  ```
  ┃▸   one request                          ┃
  ┃  ✓ sequence, one connection             ┃
  ┃    sequence, separate connections       ┃
  ┃    at once, single packet               ┃
  ┃    last byte held, then sent together   ┃
  ┃    HTTP/1.1, one connection each        ┃
  ┃    Rename group…                        ┃
  ```
  The two note rows have the indent of the modes (bold muted in `.ansi`), there is no rule before `Rename group…` although the code adds one (`tools/recast/group.rs:327-351`), and `one request` does not say that `Cast group` then sends only the shown item.
- Skill: Visual Hierarchy and Accessibility (meaningful labels; stable spacing).
- Change: notes are indented under their mode, a rule separates the verbs, and `one request` carries a note (`sends only the shown item`).
- Acceptance: the menu shows the notes two cells further in and a `───` row above `Rename group…`.
- Bucket: fix now
- Files: `tools/recast/group.rs`, `menu.rs`
- Verified by: live run and capture

### GROUP-09  Nothing on screen says what a group is for
- Severity: minor
- Screen: dlg-recast-group, recast-group   Sizes: all
- Evidence: `captures/dlg-recast-group/80x24__add-new.txt`: `Add GET / to  New group… ▾`, `Name`, `Mode  sequence, one connection ▾`, `Nothing is sent.` The bar button is `[ Group… ]`. No line says that a group is several requests sent together, in order or at once.
- Skill: Visual Hierarchy and Accessibility (meaningful labels); owner's rule on first-time legibility.
- Change: the Add state has one muted line, e.g. `A group sends its requests together: in order, or at the same moment`.
- Acceptance: `Ctrl+F5` on an ungrouped item shows that line at 80x24.
- Bucket: fix now
- Files: `tools/recast/group.rs`
- Verified by: capture

### GROUP-10  Stacked dialogs and a stale status row (CONV-24 applied here)
- Severity: minor
- Screen: dlg-recast-group, dlg-recast-group-confirm   Sizes: all
- Evidence: `captures/dlg-recast-group-confirm/80x24__delete.txt` (`Delete group?` inside the Group box, fragments `I`, `1`, `▸ 2`, `C`, `S`, `[` of the lower dialog on both sides); `captures/dlg-recast-group/80x24__edit.txt` last row `Recast │ Intercept off  Ln 1, Col 1 · 0/155 B   No body · CRLF │ ◆ example` (no `› Group` at 80, the editor caret under a modal at every size).
- Skill: Input, Focus, and Editing › Modal dialog; CONV-24 (local fix).
- Change: while `Delete group?` is up the Group dialog is not drawn; the status row reads `Recast › Group` with no caret segment.
- Acceptance: Edit dialog, `[ Delete group ]`: only one box on screen; with the Group dialog open at 80x24 the last row starts `Recast › Group │`.
- Bucket: fix now
- Files: `tools/recast/group.rs`, `tools/recast.rs`, `ui/status_bar.rs`
- Verified by: capture

### GROUP-11  Group verbs without a chord; under 150 columns no group menu on the keyboard
- Severity: minor
- Screen: recast-group   Sizes: 80x24, 120x40
- Evidence: keymap.md:218 (`recast.group_mode_menu`, `group_rename`, `group_delete`, `group_remove_item`, `group_marked` unbound); the bench menu needs the rail (`captures/recast-group/200x60__bench-group-menu.txt`); at 120 the chip menu opens by click only (`captures/recast-group/120x40__mode-menu-open.txt`). The footer of a group member shows no group key at all (`^Space cast · ^G go to · M-Sh-. history · ^P palette · M-; menu`), not even the bound `Shift+F5`.
- Skill: Input, Focus, and Editing (footer for currently available actions); owner's parity rule.
- Change: a group member's footer shows `Sh-F5 cast group` and `^F5 group`; the chip's menu is reachable from the Space menu or the pane menu.
- Acceptance: on a group member at 120x40 the status row contains `cast group`.
- Bucket: fix now for the two footer hints (existing bindings); needs owner decision for the unbound verbs (options: a chord for the mode menu; a Space-menu row; leave to the palette. Recommend a Space-menu row).
- Files: `tools/recast.rs` (hints), `shell/quick_menu.rs`
- Verified by: live run and capture

### CAST-02  Cast Settings footer: hints that only refuse, and the view keys missing
- Severity: minor
- Screen: cast-settings   Sizes: all
- Evidence: `captures/cast-settings/120x40__view-4.txt` last row on the options view: `Enter run · ^G go to · F8 mode · e edit decoded · t transmute · ^P palette · Space menu`; `80x24__view-3.txt`: `Enter run · e edit decoded · ^P palette · Space menu`. With nothing selected `e` answers `Select bytes first · …` (live). `1`–`4`, `h/l`, `y` and `Esc back` are never in the footer (`back` is the last of four hints, `tools/recast/settings.rs:36-47`, and gives way first).
- Skill: Input, Focus, and Editing ("Show a short footer for currently available actions"); CONV-17.
- Change: the footer shows `e`/`t`/`y` only on the selection view with a selection, and always `1-4 view` and `Esc back`.
- Acceptance: focus Cast Settings, `4`: the last row has no `edit decoded` and contains `view` and `back` at 120x40; `back` at 80x24.
- Bucket: fix now
- Files: `tools/recast/settings.rs`
- Verified by: capture and live run

### CAST-03  At 80 columns the focused pane is titled `Settings`
- Severity: minor
- Screen: cast-settings   Sizes: 80x24
- Evidence: `captures/cast-settings/80x24__view-2.txt` `│━ ▸ Settings ━━━ sel  req  resp  opts ━`, unfocused `│─ Cast Settings  sel  req  resp  opts ─` (`80x24__selection-decoded.txt`). `tools/cast_settings/render.rs:83`.
- Skill: Responsive Behavior; Visual Hierarchy and Accessibility (labels).
- Change: the title stays `Cast Settings`; the switcher gives way instead (only the active view's chip, or `1/4`).
- Acceptance: 80x24, focus the pane: the rule contains `Cast Settings`.
- Bucket: fix now
- Files: `tools/cast_settings/render.rs`
- Verified by: capture

### CAST-04  Text cut at the pane's edge with no cue
- Severity: minor
- Screen: cast-settings   Sizes: 80x24, 120x40
- Evidence: `captures/cast-settings/120x40__selection-decoded.txt` last pane row `Edit decoded changes the request: HEXE` (sentence ends there); `80x24__view-4.txt`: `· one hop per clic…` and the line `Saved with this tab.` absent. No `↓ N more`.
- Skill: Responsive Behavior (clipping); CONV-14.
- Change: explanatory lines are short enough to fit 38 cells or are dropped whole; a pane with rows below shows `↓ N more` on its last row.
- Acceptance: 80x24 options view: no `…` inside a sentence; 120x40 selection view: last row is either a whole sentence or the cue.
- Bucket: fix now
- Files: `tools/cast_settings/render.rs`, `tools/cast_settings/mod.rs`
- Verified by: capture

### CAST-05  Options view: no row cursor, active value marked by underline only, a button drawn in prose
- Severity: minor
- Screen: cast-settings   Sizes: all
- Evidence: `captures/cast-settings/120x40__opts-keyboard-enter.txt`: `   Follow redirects on  off` is the selected row (selection background in `.ansi`, no `▸`; the selection view has `▸ url-decode`). Both values are accent; the active one is bold underlined. The help text `a 3xx offers [ Follow redirect ] · one hop per click` prints a button that is not a click target.
- Skill: Visual Hierarchy and Accessibility (pair status with text or shape); CONV-16.
- Change: the selected option row has the `▸` cursor; the active value sits on the `selection` chip style like the view switcher; the help text names the button without brackets.
- Acceptance: `4`, `Down`: a `▸` precedes `Follow redirects`; in a NO_COLOR capture the active value is distinguishable from the other.
- Bucket: fix now
- Files: `tools/cast_settings/render.rs`
- Verified by: live run and capture (`.ansi`)

### CAST-06  `Follow redirect?` asks twice for one hop and cuts the reason
- Severity: minor
- Screen: dlg-recast-follow   Sizes: all
- Evidence: `captures/dlg-recast-follow/120x40__other-host-confirm.txt` (`http://localhost:23301 is loopback or private network`), then after `Y`, `captures/dlg-recast-follow/120x40__second-confirm-resolves.txt`: `┃http://localhost:23301 resolves to ::1 (loopback or pri…┃`. Neither names the path (`/landed`). `tools/recast/settings.rs:926-943` (60-cell cut), `:461`.
- Skill: Input, Focus, and Editing › Destructive action ("exact target and consequence"); CONV-04.
- Change: one dialog names the full URL and the address it resolves to on two lines; a second question appears only if the address changed.
- Acceptance: a 302 from `127.0.0.1` to `http://localhost:<port>/landed`, `[ Follow redirect ]`: the box shows `/landed` and no `…`; one `Y` sends.
- Bucket: fix now
- Files: `tools/recast/settings.rs`, `hexe-core/src/recast/redirect.rs`
- Verified by: live run (`a07-t`, own loopback redirect server) and capture

### CAST-07  Cast Settings dialogs do not follow the dialog recipe (CONV-24 applied here)
- Severity: minor
- Screen: dlg-cast-edit-decoded, dlg-cast-transmute   Sizes: all
- Evidence: `captures/dlg-cast-edit-decoded/80x24__open.txt`: `[ Apply ]  [ Cancel ]` above `Enter applies · Esc cancels`, left-aligned; `captures/dlg-cast-transmute/80x24__open.txt`: same order, the box covers the action bar (row 2) and the picked row has no `▸` (selection background only). `tools/cast_settings/render.rs:444-510,515-`.
- Skill: Input, Focus, and Editing › Modal dialog; CONV-24 (local fix).
- Change: key line directly above the buttons, the picked operation carries the `▸` cursor.
- Acceptance: `t`: the row above `[ Apply ]` is the key line; the first list row starts with `▸`.
- Bucket: fix now
- Files: `tools/cast_settings/render.rs`
- Verified by: capture

### CAST-08  What "Cast Settings" is cannot be told from the pane
- Severity: minor
- Screen: cast-settings   Sizes: all
- Evidence: `captures/cast-settings/120x40__view-3.txt`: the pane titled `Cast Settings` shows `Status 200 OK`, `Type`, `Size`, `Time`, `Title`; three of four views are read-only facts and a decoder, one (`opts`) holds two settings. The chips read `sel  req  resp  opts` below 182 columns.
- Skill: Visual Hierarchy and Accessibility (meaningful labels); owner's rule on first-time legibility.
- Change: each view opens with a muted one-line heading (`Selection, decoded`, `What this request carries`, `What came back`, `How this tab is sent`), or the full chip words are used whenever they fit (they fit at 120: 58 cells).
- Acceptance: 120x40, `Shift+F7`: the rule reads `selection  request  response  options`.
- Bucket: fix now
- Files: `tools/cast_settings/render.rs:60-75`
- Verified by: capture

### CAST-09  Cast Settings is a column only from 182 cells
- Severity: polish
- Screen: cast-settings   Sizes: 120x40
- Evidence: `captures/cast-settings/120x40__selection-decoded.txt` (pane under the response from row 23, response keeps 19 of 36 rows); `200x60__selection-decoded.txt` (third column); `tools/recast/render.rs:279,286-290`. It did not cover the response at 80x24 or 80x18 (`captures/cast-settings/80x18__focused-covers-response.txt`: response keeps 5 rows).
- Skill: Choose the Layout from the Work (stable panel roles).
- Change: owner's call whether the pane's place should be the same at 120 and 200.
- Bucket: needs owner decision. Options: (a) keep; (b) always under the response, never a column; (c) column from 150 with 50-cell columns. Recommend (a): nothing breaks, and state is kept across the switch.
- Files: `tools/recast/render.rs`
- Verified by: capture and live run

### CAST-10  A new selection does not bring the selection view forward
- Severity: polish
- Screen: cast-settings   Sizes: all
- Evidence: live: pane on `opts`, 8 bytes selected in the request (`7:9 · 8 B sel` in the status row), the pane still showed `HTTP version … Follow redirects`; `t` then worked on the unseen selection.
- Skill: Choose the Layout from the Work (keep the needed data in view).
- Change: owner's call: selecting bytes while the pane is open switches it to `sel`, or the `sel` chip shows a mark that a selection is waiting.
- Bucket: needs owner decision. Options: (a) auto-switch; (b) mark on the chip (`sel •`); (c) leave. Recommend (b).
- Files: `tools/recast/settings.rs`, `tools/cast_settings/render.rs`
- Verified by: live run

### GROUP-12  Bench group menu has no rule between group rows and item rows
- Severity: polish
- Screen: recast-group   Sizes: 200x60
- Evidence: `captures/recast-group/200x60__bench-group-menu.txt`: `Delete group…` directly above `item POST /login`, although `tools/recast/group.rs:378` adds a separator (same symptom as GROUP-08).
- Skill: Visual Hierarchy and Accessibility (stable spacing).
- Change: a rule between the two sections.
- Acceptance: right click on a grouped bench row: a `───` row above `item …`.
- Bucket: fix now
- Files: `menu.rs`
- Verified by: live run and capture

## Noticed, left alone

- Group 6: after `Ctrl+Z` back to the sent text the tab keeps `•` and `draft` (`captures/cast-settings/80x18__unfocused-after-esc.txt` row 1).
- Group 6: `Tab` order is response → Cast Settings → request, so the pane is one `Tab` from the response but two from the request.
- Group 4 (dialog widget): `F1` opens no help under any Recast-drawn dialog; not checked for the shared widget.
- Group 6: Recast sizes `914 B`, `1,551 B` (CONV-13).
- conventions.md CONV-17 and CONV-22 list the chip `▾` as silent and mouse-only; see Summary 5.

## Could not verify

- Cast Settings selection view on hostile bytes while focused, `decoding…`, `Too large to decode here`, the `Make room` state (needs under 3 pane rows).
- Chip warning states (`1 item has no target`, mode problems) and `casting k of n ↻` on screen.
- Race modes (`at once, single packet`) and the `[ + Capture ]` flow beyond capD's capture.
- NO_COLOR rendering of the Group dialog and the options view (read from truecolor `.ansi` only).
- `Ctrl+Enter` apply (kitty only).

## Extra captures taken

- `captures/before/dlg-recast-follow/{120x40,80x24,200x60}__other-host-confirm`, `120x40__second-confirm-resolves`
- `captures/before/dlg-recast-group/120x40__add-mode-focused`, `120x40__edit-button-focused`
- `captures/before/recast-group/120x40__mode-menu-open`, `120x40__cast-group-sent-no-confirm`, `200x60__bench-group-menu`
- `captures/before/cast-settings/120x40__help-from-pane`, `120x40__opts-keyboard-enter`, `80x18__focused-covers-response`, `80x18__unfocused-after-esc`
- `captures/before/dlg-cast-transmute/120x40__chain-one-step`
