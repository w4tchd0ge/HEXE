# Group 3: Dialogs, context menu, verbs (tag `g03-dialogs`)

Screens: `dlg-widget`, `dlg-command-review`, `dlg-quit`, `dlg-config-broken`, `dlg-db-damaged`, `dlg-shell-default-note`, `ovl-context-menu`, `menu-pivot`,
`menu-quick-cast`, `menu-hooks`, `dlg-pipe-output`, `dlg-variables`. Binary `hexe-before`, lens shell. Paths are relative to `crates/hexe-tui/src/` unless they start
with `hexe-core/`. Captures are `captures/before/<id>/<WxH>__<state>.txt`. Live checks ran in instance `a03-m` (example project, loopback only; stopped).

## Summary

1. The shared dialog widget is sound: target, consequence, key line, Cancel default for destructive dialogs, focus back on the same row. Its problems are at the edges
   (tall "review" dialogs, a cut title, notices with two buttons that do the same).
2. The context menu is where this group loses the most. The pivot section, which is the core idea of hexe, has rows that do nothing, a row that sends to Recast under a
   name that does not say so, and no `Send to Recast` on a Map path that has a request behind it.
3. A menu opened with the mouse scrolls its own pivot rows out of view (`▴ N above`) and stays short although the screen has room; at 80x24 the request-editor menu
   pages at both ends.
4. Letters typed in a menu jump to or run rows. This is shown nowhere, and it contradicts the key printed in the menu's own right column (`Comment…  c`: `c` goes to
   `Create finding from this`).
5. Quick Cast works and its title names the point (`Quick Cast · param.value`), but check names are cut at 40 characters whatever the width, and every severity is red.

Counts: 24 findings (MENU 16, DLG 8). Major 4, minor 15, polish 5. Fix now 21, needs owner decision 3 (MENU-06, MENU-09, DLG-08).

## Works well, leave alone

- `Delete history item?`: `#1 GET /`, `It is removed from the project for good`, `Del or Y deletes · Esc keeps it`, Cancel filled; `Enter` keeps and focus returns to
  row 1 (live). Same recipe for `Delete credential?`.
- `Quit hexe?` lists what is lost (`The temporary project will be deleted`, `The proxy on 127.0.0.1:N will stop`); `Tab` moves to Cancel and `Enter` then stays (live).
- Disabled menu rows carry their reason in the right column (`read-only`, `nothing selected`, `nothing to undo`, `for a path`, `broader rule`), and `…` marks rows that
  open something.
- A selection that is exactly a parameter value gives `Pivot · q=hexe` and `Quick Cast · param.value` with only the matching checks, ordered by severity
  (`menu-quick-cast/120x40__param-value`).
- `→ requests to 127.0.0.1:9009` lands in Traffic › all with the filter `host:127.0.0.1 port:9009` already applied (live): one key, no typing.
- Finding to a request ready to send: `.`, `Enter`, then `Alt+Shift+R` (live). The path is short; only its label is wrong (MENU-03).
- The pipe result names a failure in text (`! the command failed · exit 3`), not by colour, and its body scrolls with `End` / `PgDn` while the buttons stay.
- `Variables` empty state says both ways to make one and shows a two-line `variables.toml` example.
- Menus and dialogs keep the status row free (`menu_area`, `ui/menu.rs:335`) in the normal case, so `Enter run · Esc close` stays readable at 80x24.
- No escape or hidden character reached a menu title in the hostile captures (`ovl-context-menu/*hostile-*`, `menu-pivot/120x40__hostile-menu-open`).

## Findings

### MENU-01  Pivot rows that do nothing and say nothing
- Severity: major
- Screen: menu-pivot   Sizes: all
- Evidence: `menu-pivot/120x40__host-pivot-menu.txt`:
  ```
  ┃  Enrich                              ┃
  ┃  → 9000 tcp open (http)              ┃
  ┃  Orchestrate                         ┃
  ┃  → run a tool on 127.0.0.1           ┃
  ```
  Live on the Map host row: `.`, `Down`, `Enter` (the service row) and `.`, `Down`, `Down`, `Enter` (run a tool): the menu closes, the selection stays on the host, no
  toast (`menu-pivot/120x40__after-orchestrate-row-nothing.txt`, last row is the ordinary hint line). Live on a finding: `.`, `Down`, `Enter` on `→ open the finding`:
  nothing changes (it is the finding already open). `app.rs:2961-2976` (`FocusNode`, `FocusService`, `Orchestrate`), `app.rs:2998-3010` (`OpenFinding`);
  `map-surface/*after-pivot-focus-service` shows the same.
- Skill: Input, Focus, and Editing › Basic navigation; State and Async Work (an action shows its result). CONV-05, CONV-17.
- Change: a pivot row either lands on the thing it names (the service row becomes the selected Map row; `run a tool` opens that row's Run list) or it is not in the
  menu. A row that cannot act in this project says why in a toast (`External tools are unavailable in the example project`). `open the finding` is not offered on the
  finding itself.
- Acceptance: Map, host row, `.`, `Down`, `Enter`: the row `9009 http` is selected and the status row's left segment names it. `.`, `Down`, `Down`, `Enter`: the Run
  list is open or a toast gives the reason. Findings list, `.`: no row `→ open the finding`.
- Bucket: fix now
- Files: `app.rs` (`run_pivot`, shared), `tools/target/surface_ops.rs` (receives `ShowGraphNode`, group 10), `hexe-core/src/graph/derive.rs:1440-1460`
- Verified by: live run

### MENU-02  A Map path with a request behind it has no Send to Recast in its menu
- Severity: major
- Screen: menu-pivot   Sizes: all
- Evidence: `menu-pivot/120x40__path-pivot-menu.txt` (`/admin`, one request, #13):
  ```
  ┏ Pivot · /admin ━━━━━━━━━━━━━━━━━━━━━━━━━━┓
  ┃  Related                                 ┃
  ┃▸ → requests under /admin (1)             ┃
  ┃──────────────────────────────────────────┃
  ┃  Include in scope                      a ┃
  ```
  No `Send to Recast` or `Send to Ritual` row anywhere in the menu, while the card beside it lists `recast #13  ^R` and `ritual on #13  M-I` under Next (same capture,
  right column). Node kinds checked: request (has it), parameter value (has it), finding (has it under another name, MENU-03), path with requests (missing), host and
  service (none; they have no single request). `menu.rs:1106-1116` (`pivot_equivalent`), `hexe-core/src/graph/derive.rs` (endpoint pivots).
- Skill: Choose the Layout from the Work (the repeated action is "get to a request ready to send"); owner's rule on the pivot path.
- Change: the menu of a path that has at least one recorded request offers `Send to Recast` and `Send to Ritual` for its newest request, with the same chord labels the
  card shows; an unseen path offers `Request it in Recast`.
- Acceptance: Map, select `/admin`, `.`: a row `Send to Recast` with `Ctrl+R` in the right column; `Enter` on it gives `✓ Sent to Recast #N`.
- Bucket: fix now (adds menu rows for existing actions, no new chord)
- Files: `hexe-core/src/graph/derive.rs`, `menu.rs`, `tools/target/services/menu.rs` (group 10)
- Verified by: live run

### MENU-03  `→ the request behind this finding` sends to Recast without saying so
- Severity: major
- Screen: menu-pivot   Sizes: all
- Evidence: `menu-pivot/120x40__finding-pivot-keyboard.txt`:
  ```
  ┃  Related                                             ┃
  ┃▸ → the request behind this finding                   ┃
  ```
  Live: `Enter` on it leaves the Findings screen as it is and toasts `✓ Sent to Recast #1 · Alt+Shift+R shows it`. `app.rs:3068-3070` maps `OpenRequest` to
  `SendToRecast`; the label is at `hexe-core/src/graph/derive.rs:1434`. Every other `→` row navigates. There is no row that shows the request in Traffic.
- Skill: Visual Hierarchy and Accessibility (meaningful labels); CLAUDE.md rule 9 is kept (nothing is sent), but the name hides what happens.
- Change: the row reads `Send its request to Recast` and sits with the other Send rows; a second row `→ its request in Traffic` selects the exchange in Traffic.
- Acceptance: Findings list, `.`: both rows present; the first toasts `Sent to Recast`, the second shows Traffic with `#N` selected.
- Bucket: fix now
- Files: `hexe-core/src/graph/derive.rs`, `app.rs` (`complete_pivot`, shared)
- Verified by: live run

### MENU-04  A menu opened with the mouse hides its pivot rows and stays short
- Severity: major
- Screen: ovl-context-menu, menu-pivot   Sizes: all, worst at 80x24
- Evidence: `menu-pivot/80x24__rightclick-top-row-pivots-scrolled.txt` (right click on line 1 of the request editor, live):
  ```
   Traffic  #6 · pro┏ Pivot · request #6 ━━━━━━━ ▴ 3 above ┓
  ─ Request · 287 B ┃    this host also has 9009 tcp open  ┃
  ...
                    ┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━ ▾ 4 more ┛
  ```
  The title says Pivot and the pivot rows are the ones scrolled away. `scans-menu/80x24__issue-menu.txt`: `▴ 6 above`, seven rows drawn, fifteen screen rows free
  below. `findings-menu/80x24__list-menu.txt`: `▴ 1 above` with eight rows free below. Cause: rows that arrive above the row under the pointer are cut from the
  menu's height instead of letting it grow downward (`ui/menu.rs:271-306`, `want.1 - pinned`).
- Skill: Responsive Behavior ("keep the selected item visible while collapsing secondary panels"); CONV-20 (local fix).
- Change: when the pivot rows arrive, the row under the pointer stays where it is and the menu grows downward (or moves up as a whole when the pointer has not been
  over a row yet), so every row is visible whenever the screen has the height. `▴ N above` appears only when the menu is taller than the screen.
- Acceptance: 80x24, Jobs › scans, right click an issue: no `▴` cue. 120x40, right click line 1 of a request editor: the first row under the title is `Related`.
- Bucket: fix now
- Files: `ui/menu.rs`, `menu.rs`
- Verified by: live run

### MENU-05  A key printed in the menu does something else inside the menu
- Severity: minor
- Screen: ovl-context-menu   Sizes: all
- Evidence: `ovl-context-menu/120x40__letter-c-not-comment.txt` (Traffic row, `.`, then `c`):
  ```
  ┃▸ Create finding from this   Alt+F ┃
  ...
  ┃  Comment…                       c ┃
  ```
  The right column says `c` is Comment; in the menu `c` moves to the next row whose label starts with C. Same on the Map menu: `Include in scope  a`,
  `Show these requests in Traffic  t`, `Expand everything below  *` (typing `a`, `t` finds no row). `menu.rs:800-840`.
- Skill: Input, Focus, and Editing (a binding that contradicts what the same key does elsewhere).
- Change: while a menu is open, a single key shown in a row's right column runs that row; first-letter jump applies only to letters no row shows.
- Acceptance: Traffic row, `.`, `c`: the comment prompt opens. Map row, `.`, `t`: Traffic opens filtered.
- Bucket: fix now
- Files: `menu.rs`
- Verified by: live run

### MENU-06  Typing a letter runs a row, and nothing says so
- Severity: minor
- Screen: ovl-context-menu, menu-pivot, menu-quick-cast   Sizes: all
- Evidence: live: Traffic row menu, `d` opened `Delete history item?` at once; editor menu, `q` opened Quick Cast; in the pivot section the first letter of
  `→ requests to…` is `r`, so `r` runs it. Status row in every menu capture: `Enter run · Esc close · ^P palette` (`menu-pivot/80x24__menu-open.txt`). No row marks
  its letter. `menu.rs:797-840`; conventions 1.6.
- Skill: Input, Focus, and Editing ("Show a short footer for currently available actions").
- Change: the menu's status row reads `Enter run · letter jump · Esc close`; a unique letter highlights the row and `Enter` runs it, as it already does for rows
  that start a tool.
- Acceptance: Traffic row, `.`, `d`: `Delete…` is highlighted, no dialog; `Enter` opens it.
- Bucket: needs owner decision. Options: (a) letter only highlights, footer says `letter jump` (recommended: no row runs from one stray key, and Quick Cast's check
  rows, which send traffic, are covered too); (b) keep run-on-unique and underline each row's letter like the Space menu does; (c) keep, add the footer hint only.
- Files: `menu.rs`, `ui/menu.rs`, `ui/status_bar.rs` (group 1)
- Verified by: live run

### MENU-07  Menu title names the wrong thing
- Severity: minor
- Screen: ovl-context-menu, menu-pivot   Sizes: all
- Evidence: `ovl-context-menu/120x40__hostile-wide-editor-menu.txt` (opened in the response pane) and `ovl-context-menu/80x24__editor-menu-selection.txt`:
  `┏ Pivot · request #1 ━━━` over Cut / Copy / Paste rows. `menu-pivot/120x40__finding-pivot-keyboard.txt`:
  `┏ Pivot · finding 01a20bd3-7de6-7a38-a157-4f4d028aa266 ┓` while the list calls it `F-1`. `app.rs:410-429`, `app.rs:2396-2399`.
- Skill: Visual Hierarchy and Accessibility (meaningful labels). CONV-20 (local fix).
- Change: the title is the thing the menu acts on in the words the screen uses: `F-1 · GET /api/v1/export`, `request #1 · response`, `q=hexe`.
- Acceptance: Findings list, `.`: the top border holds `F-1`, no UUID. Exchange, response focused, `Alt+M`: the title ends in `response`.
- Bucket: fix now
- Files: `app.rs` (`pivot_node_title`, `open_menu`, shared), `tools/findings/mod.rs:3440` (group 13, supplies the short id)
- Verified by: capture, live run

### MENU-08  The paging cue is drawn over the title
- Severity: minor
- Screen: ovl-context-menu   Sizes: 80x24, 120x40
- Evidence: `findings-menu/80x24__list-menu.txt` and `120x40__list-menu.txt`:
  `┏ Pivot · finding 01a20b21-a76b-7ed0-b84c-e0 ▴ 1 above ┓` (the id loses its last 14 characters with no `…`). `ui/menu.rs:358-375` fits the title to the full
  width, `ui/menu.rs:574-580` then writes the cue on the same border.
- Skill: Responsive Behavior (clipping); CONV-04.
- Change: the title is shortened with `…` to leave room for the cue.
- Acceptance: any menu with `▴ N above` and a long title: the title ends in `…` one cell before the cue.
- Bucket: fix now
- Files: `ui/menu.rs`
- Verified by: capture

### MENU-09  The request-editor menu pages at 80x24
- Severity: minor
- Screen: ovl-context-menu   Sizes: 80x24
- Evidence: `ovl-context-menu/80x24__editor-menu-selection.txt`: 22 rows then `┗━━━ ▾ 7 more ┛`; hidden are `Copy URL`, `Copy as curl command`, `Copy as HTTP
  request`, `Line wrap`, `Line numbers`. Four of the visible rows can never act on a recorded message: `Cut  read-only`, `Paste  read-only`,
  `Convert selection  read-only`, `Insert Oracle payload  read-only`. `menu.rs:1023` (`editor_entries`).
- Skill: Responsive Behavior; app-patterns.md "Compose Only What the Task Needs".
- Change: on a read-only message the edit rows that can never apply are folded into one muted line or left out, so the menu fits 80x24 without paging.
- Acceptance: 80x24, exchange, request focused, `Alt+M`: no `▾` cue; `Copy as curl command` is visible.
- Bucket: needs owner decision. Options: (a) leave the four rows out on a read-only message (recommended); (b) one muted row `Editing · read-only`; (c) move
  `Copy as` into a submenu like `Selection ▸`; (d) leave.
- Files: `menu.rs`
- Verified by: capture

### MENU-10  Quick Cast cuts check names at 40 characters at every width
- Severity: minor
- Screen: menu-quick-cast   Sizes: all
- Evidence: `menu-quick-cast/200x60__data.txt` and `120x40__param-value.txt`:
  ```
  ┃  Database error text after an unbalanced…   med ┃
  ┃  Template-engine error text after an unb…   med ┃
  ┃  Stack trace or file path disclosed afte…   med ┃
  ```
  The menu is 51 cells wide on a 200-column screen. `tools/insertion/mod.rs:33` (`MAX_CHECK_LABEL = 40`), `:321-329` (counts characters, not cells), used at
  `verbs/app.rs:50`; the menu cap is `ui/menu.rs:33` (56).
- Skill: Responsive Behavior ("Use constraints and content priorities"); Terminal Capability Policy › Unicode layout (cut by cell width).
- Change: a check name is shown in full when the screen has the width; it is cut with `…` only by the menu's real width.
- Acceptance: 120x40, select `hexe` in `/search?q=hexe`, `Alt+M`, `Quick Cast…`: the row reads `Database error text after an unbalanced quote` (or its full name),
  no `…`.
- Bucket: fix now
- Files: `verbs/app.rs`, `ui/menu.rs` (a wider cap for a titled pick list); `tools/insertion/mod.rs` is group 12's
- Verified by: capture, live run

### MENU-11  Every severity in Quick Cast is red
- Severity: minor
- Screen: menu-quick-cast   Sizes: all
- Evidence: `menu-quick-cast/120x40__data.ansi`: `info`, `low`, `med`, `high` all in `danger` bold. `ui/menu.rs:439-442` paints any tag in `theme.danger`;
  `menu.rs:74`.
- Skill: Visual Hierarchy and Accessibility (semantic slots). CONV-15 (local fix).
- Change: `high` red, `med` amber, `low` blue, `info` muted, as in the Findings list.
- Acceptance: `.ansi` of the Quick Cast menu: the `info` cells carry the muted colour, `low` the info colour.
- Bucket: fix now
- Files: `menu.rs` (a tag carries its style), `ui/menu.rs`, `verbs/app.rs`
- Verified by: capture

### MENU-12  `Pivot · loading…  loading`, and Enrich rows that read as remarks
- Severity: minor
- Screen: menu-pivot   Sizes: all
- Evidence: `menu-pivot/120x40__loading-attempt.txt`: `┃  Pivot · loading…         loading ┃` (`menu.rs:1153-1156`).
  `menu-pivot/120x40__menu-open.txt`: `┃  this host also has 9008 tcp open ┃` under `Enrich`, with no `→`, for a request that itself went to port 9008. Live:
  `Enter` on it opens the Map on the host. `hexe-core/src/graph/derive.rs:1478`, `enrich.rs:72`.
- Skill: Visual Hierarchy and Accessibility (meaningful labels); State and Async Work (loading state).
- Change: the loading row reads `loading related items…` once. A row that navigates starts with `→` and names where it goes (`→ 127.0.0.1 in Map · 9008 tcp open`);
  the request's own port is not called "also".
- Acceptance: `.` captured at once: the word `loading` appears once. Traffic row, `.`: every selectable row of the pivot section starts with `→`.
- Bucket: fix now
- Files: `menu.rs`, `hexe-core/src/graph/derive.rs`
- Verified by: capture, live run

### MENU-13  The same destination twice in one menu
- Severity: minor
- Screen: menu-pivot   Sizes: all
- Evidence: `menu-pivot/120x40__service-pivot-menu.txt`:
  ```
  ┃▸ → requests to 127.0.0.1:9009        ┃
  ...
  ┃  Show these requests in Traffic    t ┃
  ```
  `menu.rs:1106-1116` removes a pivot only when it equals Send to Recast, Ritual or Comparer.
- Skill: app-patterns.md "Compose Only What the Task Needs".
- Change: one row for "these requests in Traffic", in the pivot section, with the `t` key shown.
- Acceptance: Map, service row, `.`: `Traffic` appears in one row only.
- Bucket: fix now
- Files: `menu.rs`, `tools/target/services/menu.rs` (group 10)
- Verified by: live run

### MENU-14  Quick Cast does not say what it will hit or that `Enter` sends
- Severity: minor
- Screen: menu-quick-cast   Sizes: all
- Evidence: `menu-quick-cast/80x24__data.txt`: title `Quick Cast · any check`, first row `scan the selection with one check`, then 20 checks. Nothing names the
  selected bytes or the host; `any check` (shown when no check's context matches, `verbs/app.rs:54-59`) reads as a choice, not as "no check is made for this
  selection". Not run live (it sends requests).
- Skill: Input, Focus, and Editing › Destructive action ("Show the exact target and consequence"); first-time legibility of the witch names.
- Change: the first row names target and effect, for example `sends probes for "Host:" to 127.0.0.1:9008 · Enter runs one check`; the title for an unmatched
  selection reads `Quick Cast · no check is made for this selection · all 20 shown`.
- Acceptance: the Quick Cast menu shows the selected text (cut with `…`) and the host in its first row at 80x24.
- Bucket: fix now
- Files: `verbs/app.rs`
- Verified by: capture

### DLG-01  A tall result or review dialog covers the status row and hides how to scroll
- Severity: minor
- Screen: dlg-pipe-output, dlg-command-review   Sizes: all
- Evidence: `dlg-pipe-output/80x24__failed-long-output.txt`:
  ```
             ┃  17                                                   ▼┃ref="/stati
             ┃    Enter sends the output to Transmuter · Esc closes   ┃
             ┃        [ To Transmuter ]   [ Copy ]   [ Close ]        ┃
   Traffic › ┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
  ```
  The box takes the last screen row (`ui/overlay.rs:743`, `place(area, dialog_w, area.height, 0)`); the only scroll cue is one `▼` cell
  (`ui/overlay.rs:762-778`); `End`, `PgDn` scroll (live) but no line says so. Same at 120x40 (`120x40__failed-long-output.txt`).
- Skill: Input, Focus, and Editing ("Keep essential instructions visible"); CONV-14.
- Change: the dialog stops one row above the status row; the cue reads `↓ N more` / `↑ N above` on the border; the key line names the scroll keys while the body
  is longer than the box.
- Acceptance: 80x24, pipe `seq 60`: the last screen row still shows `Traffic › Pipe · exit 0 …`; the bottom border shows `↓ N more`.
- Bucket: fix now
- Files: `ui/overlay.rs` (`render_review_scroll`)
- Verified by: live run

### DLG-02  After a failed pipe the error text is the last thing shown
- Severity: minor
- Screen: dlg-pipe-output   Sizes: all
- Evidence: same run (`seq 60; echo oops >&2; exit 3`): the first screen is `! the command failed · exit 3`, the command, `stdout · 171 B`, then numbers;
  `stderr · 5 B` / `oops` come after 40 stdout lines and `… 20 more lines` (seen only after `End`). The filled button is still `[ To Transmuter ]`.
  `verbs/app.rs:404-412` (stdout first), `:192`.
- Skill: State and Async Work (failed I/O); empty, loading and error states say what happened.
- Change: when the command failed, stderr is shown before stdout and `[ Close ]` is the filled button.
- Acceptance: pipe `seq 60; echo oops >&2; exit 3`: `oops` is on the first screen at 80x24; `Enter` closes.
- Bucket: fix now
- Files: `verbs/app.rs`
- Verified by: live run

### DLG-03  A dialog title longer than the box is cut by the corner
- Severity: minor
- Screen: dlg-widget, dlg-command-review   Sizes: 80x24, 120x40
- Evidence: `dlg-run-confirm/80x24__out-of-scope.txt`: `┏ Out of scope · run nmap: SSH algorithms, host key, auth┓` (no `…`, no space before the corner), and the status
  row there is `Map │ Intercept off │ ◆ temporary` without the dialog title. `ui/overlay.rs:209` (`overlay_block`), `:109` (`dialog_width`, 58 unless sized to
  content).
- Skill: Responsive Behavior (clipping). CONV-04 (local fix).
- Change: the box widens to its title up to the screen width; past that the title ends in `…`.
- Acceptance: the out-of-scope run confirm at 80x24 shows the whole title or one ending in `… ┓`.
- Bucket: fix now
- Files: `ui/overlay.rs`
- Verified by: capture

### DLG-04  Two looks for "this command will run"
- Severity: minor
- Screen: dlg-command-review   Sizes: all
- Evidence: `dlg-run-confirm/80x24__in-scope-ffuf.txt`: `This exact command runs:` then `$ /home/…/ffuf -u …` with hanging indent.
  `dlg-run-confirm/80x24__nmap-review.txt`: the argv as two plain body lines, no `$`, no lead-in, then `Every target is in scope`. In the ffuf dialog at 80x24 the
  button row touches both borders: `┃[ Run ]   [ Edit command… ]   [ Wordlist… ]   [ Cancel ]┃`. `dialog.rs:379`, `:709`; `ui/overlay.rs:554-800`, `:1170`.
- Skill: Visual Hierarchy and Accessibility (stable spacing and labels).
- Change: every dialog that runs a tool shows the command the same way (`$` block under `This exact command runs:`); a button row that needs the full inner width
  makes the box two cells wider.
- Acceptance: nmap quick scan confirm: a line starting `$ ` holds the binary; ffuf confirm at 80x24: a blank cell between the border and `[ Run ]`.
- Bucket: fix now
- Files: `dialog.rs`, `ui/overlay.rs`, `tools/target/scan.rs` (group 11)
- Verified by: capture

### DLG-05  After `Continue with defaults` nothing says the config is not loaded
- Severity: minor
- Screen: dlg-config-broken   Sizes: all
- Evidence: `dlg-config-broken/120x40__after-continue.txt`: the ordinary Traffic screen, status row `0/20 │ Intercept off    Enter open · …`.
  `config/app_notice.rs:126-139`. The dialog itself is clear (`dlg-config-broken/80x24__data.txt`).
- Skill: Input, Focus, and Editing ("Durable errors need a retrievable location").
- Change: while a config file runs on defaults, the status row carries `! config on defaults`; a click or the palette row opens Settings › Problems.
- Acceptance: start with `[proxy` as `config.toml`, `Esc`: the last row shows `! config on defaults` at 80x24.
- Bucket: fix now
- Files: `config/app_notice.rs`, `ui/status_bar.rs` (group 1)
- Verified by: capture

### DLG-06  The pipe result's key line names one of its four keys
- Severity: polish
- Screen: dlg-pipe-output   Sizes: all
- Evidence: `dlg-pipe-output/80x24__data-message.txt`: `Enter sends the output to Transmuter · Esc closes` above `[ To Transmuter ]   [ Copy ]   [ Close ]`;
  `T`, `C` and `R` are bound (`verbs/app.rs:427-434`) and shown nowhere.
- Skill: Input, Focus, and Editing (short footer for available actions).
- Change: key line `Enter or T to Transmuter · C copies · R replaces · Esc closes` (R only when offered).
- Acceptance: the line names `C`.
- Bucket: fix now
- Files: `verbs/app.rs`
- Verified by: capture, code

### DLG-07  `Project database was damaged` has two buttons that do the same
- Severity: polish
- Screen: dlg-db-damaged   Sizes: n/a
- Evidence: code only (the state needs a damaged database): `config/app_notice.rs:83-95` builds `[ OK ]` and `[ Close ]` with the key line `Enter or Esc closes`.
  The body's path is `moved_to.display()` in full (`:72`).
- Skill: Input, Focus, and Editing › Modal dialog.
- Change: one button `[ OK ]`; the path is on its own line so it can be selected and copied whole.
- Acceptance: a unit snapshot of the dialog shows one button.
- Bucket: fix now
- Files: `config/app_notice.rs`, `dialog.rs` (a one-button notice)
- Verified by: code only

### DLG-08  Body alignment differs between dialogs of the same widget
- Severity: polish
- Screen: dlg-widget   Sizes: all
- Evidence: `dlg-widget/80x24__destructive-delete.txt` (target and consequence centred) against `dlg-widget/120x40__delete-credential.txt` (target and consequence
  left-aligned, key line centred under them); `dlg-config-broken/80x24__data.txt` (eight left-aligned lines, then a centred key line).
- Skill: Visual Hierarchy and Accessibility (stable spacing).
- Change: one rule: a body of single short lines is centred, a body with a wrapped sentence is left-aligned with a blank line before the key line.
- Acceptance: `Delete credential?` has an empty row between `…ask for another one.` and the key line.
- Bucket: needs owner decision (look). Options: (a) the rule above (recommended); (b) always left-align bodies; (c) leave.
- Files: `ui/overlay.rs`
- Verified by: capture

### MENU-15  The Hooks menu is an empty state drawn as menu rows
- Severity: polish
- Screen: menu-hooks   Sizes: all
- Evidence: `menu-hooks/80x24__empty.txt`:
  ```
  ┃  No hooks yet. Create hooks.toml in the project ┃
  ┃  folder or next to config.toml · docs/CONFIG.md ┃
  ┃▸ Reload hooks                                   ┃
  ```
  `hooks/app.rs:154-163`. `docs/CONFIG.md` is a path in the source tree, not something a user of the binary has.
- Skill: empty states say what to press next.
- Change: the text names the two real folders (the project folder and the config directory as paths) and what a hook does in five words; the docs pointer is one
  the user can open.
- Acceptance: the menu shows a path ending in `hooks.toml`.
- Bucket: fix now
- Files: `hooks/app.rs`
- Verified by: capture

### MENU-16  Row indent changes between menus
- Severity: polish
- Screen: ovl-context-menu   Sizes: all
- Evidence: `menu-pivot/80x24__menu-open.txt` (rows at column 2) against `ovl-context-menu/80x24__editor-menu-selection.txt` (rows at column 4, group headers
  `Related` / `Enrich` at column 2, because two rows have a `✓`). `ui/menu.rs:90-94`, `:417`.
- Skill: Visual Hierarchy and Accessibility (stable spacing).
- Change: group headers follow the same indent as the rows under them.
- Acceptance: in the editor menu `Related` starts in the same column as `Send to Recast`.
- Bucket: fix now
- Files: `ui/menu.rs`
- Verified by: capture

## Notes on the audit list

- Layout fit: a menu at the row and a centred dialog fit the work. Focus returns to the same row after `Esc` and after `Enter` on Cancel (live).
- NO_COLOR: the filled button and the selected menu row are reverse video (`captures/conv/120x40__nocolor-delete-dialog`); not re-tested here.
- Mouse and keyboard: every menu row and dialog button is clickable; the paging cues are click only (`MenuPage`), but `Down` scrolls, so nothing is mouse only.
  First click refused: GLOBAL-07, not repeated here.
- Quit default (CONV-03) and "Enter keeps" (CONV-02) are app-wide rulings; `dlg-shell-default-note` already uses `Y uses classic · Enter or Esc keeps lens`
  (`shell/default_note.rs:108`, code only).
- Pivot path, in keys: Traffic row to Recast 1 (`Ctrl+R`) or 2 (`.`, `s`… `Enter`); finding to Recast 2 (`.`, `Enter`); parameter value to its requests 3 (select,
  `Alt+M`, `Enter`); Map path to Recast: not in the menu (MENU-02), `Ctrl+R` from the card; Map host to its service: dead row (MENU-01). No step needs copy-paste.

## Noticed, left alone

- `→ requests carrying \`q\` (1)` while three recorded requests carry `q` (`menu-pivot/120x40__param-value-selection-menu.txt`, rows 6, 14, 20 of the list):
  count from `hexe-core` graph, not this group.
- Pipe prompt keeps the last command and typing appends to it: capB's second run shows `$ wc -cwc -c` (`dlg-pipe-output/120x40__data-selection.txt`); group 2
  (`ovl-prompt-line`).
- Tour box over the Map swallowed nothing but appeared after a pivot landed there (`Tour · Map`, live): CONV-18, group 17.
- `Recording the example session…`: for about three seconds after start no row is selected and `.` opens an untitled menu without pivots (live); group 17 / 4.
- Findings 80x24: `Tab` order list → detail → viewer is hard to follow, the viewer title changes from `Description` to `Evidence 1` with the detail row; group 13.
- `Space ▸ variables…` / `hooks…` have no letter: CONV-07.
- Leftover toast `The menu changed · click the row again` under the Quick Cast and pipe captures: GLOBAL-07.

## Could not verify

- The Findings evidence-viewer menu cut at the right screen edge (coordinator's note): at 80x24 both the right-click and the `Alt+M` menu were clamped inside the
  screen (`ovl-context-menu/80x24__findings-evidence-viewer-rightclick.txt`, `…-keyboard.txt`). Not reproduced.
- `dlg-db-damaged`, `dlg-shell-default-note`: no capture exists; code read only.
- Hooks menu with hooks, flags chip and broken-file rows; Variables with values and the `! … did not load` state; `[ Replace ]` in the pipe result: not produced.
- Running a Quick Cast row (sends traffic); the too-small variant `Terminal too small to review this command`.
- Hover timing and the real pointer path of GLOBAL-07; `ctrl+shift` chords shown in menus (tmux).

## Extra captures taken

- `ovl-context-menu/120x40__letter-c-not-comment`
- `ovl-context-menu/80x24__findings-evidence-viewer-rightclick`, `ovl-context-menu/80x24__findings-evidence-viewer-keyboard`
- `menu-pivot/120x40__after-orchestrate-row-nothing`, `menu-pivot/120x40__path-root-pivot-menu`, `menu-pivot/120x40__path-pivot-menu`,
  `menu-pivot/120x40__service-pivot-menu`, `menu-pivot/120x40__finding-pivot-keyboard`, `menu-pivot/120x40__param-value-selection-menu`,
  `menu-pivot/80x24__rightclick-top-row-pivots-scrolled`
- `menu-quick-cast/120x40__param-value`
- `dlg-pipe-output/120x40__failed-long-output`, `dlg-pipe-output/80x24__failed-long-output`
- `dlg-quit/80x24__tab-to-cancel`
