# g02 · Quick menus, palette, help (audit pass 2)

Screens: `ovl-go-menu`, `ovl-mode-menu`, `ovl-space-menu`, `ovl-prompt-line`, `ovl-palette`, `ovl-help`, `menu-lens`, `menu-view`, `menu-copy-as`, `mode-mark-rows`, `mode-resize`, `menu-marked`.
Paths are relative to `crates/hexe-tui/src/`; captures to `captures/before/`. Live runs: `a02-main` (truecolor), `a02-nc` (NO_COLOR), `a02-16` (16 colours), all stopped.

## Summary

1. The three quick menus, the palette and help all work at 80x24, 120x40 and 200x60; nothing in this group is broken at a supported size. Mark rows is **not** a no-op at 80 columns (checked live); Resize is correctly refused there with a reason.
2. Run letters are visible without colour: bold + underline in NO_COLOR, bold underlined bright yellow in 16 colours, on every row that has a letter (checked live). The coordinator's worry applies only to plain-text captures.
3. Two real defects: Resize mode lets unbound letters through to the pane under it (it edited a Recast request), and help opened inside a mode describes the wrong keys.
4. Discovery is weaker than it looks: the palette finds nothing for `help` or `event`, has no count or scroll cue, and the Go menu names seven witch-named places with no word about what they are.
5. 16 findings: 3 major, 8 minor, 5 polish; 13 fix now, 3 owner decision.

## Works well, leave alone

- Run letters as bold underlined accent inside the word or as a leading key; they survive NO_COLOR and 16 colours (`a02-nc`, `a02-16` live: `{bu}T{}raffic`, `r{bu}i{}tual`, `{bu|93}R{}ecast, new item`).
- The Space menu at 80 columns: four columns of 20 cells, short names (`scan points`), nothing clipped, counts kept (`ovl-space-menu/80x24__open.txt`). Rows are clickable (clicked `ritual` at 80x24 → `✓ Sent to Ritual #1`).
- The Mode menu: every row has a description, the live state (`hold requests · now off`) and, when unavailable, the reason in the row (`Resize panes  one pane here · open the exchange`, `Mark rows  this list has no marks`).
- Go to id prompt: digits only, error after the value and cleared on the next key, the specific `#99999 is not in the current filter`, a pasted `7⏎` does not submit, `Esc` returns to the same row.
- Palette out-of-context runs never fail silently: `Works in Recast · Alt+Shift+R goes there`, `That key works inside a mode · F8 modes`, `Nothing intercepted`.
- Help: Down/PgDn/End/Home and the wheel scroll, the border shows `↑ 3 above · ↓ 591 more`, the no-match line names the palette, undeliverable chords are marked `(kitty)`.
- `Act on N marked`: titled with the count, `Delete 2 requests…` behind a rule with `Del`, `Esc` returns to the mode with marks kept.
- Pivot path from a Traffic row: `Space r` (2 keys, or one click) gives a preloaded Recast item without leaving Traffic.

## Findings

### QUICK-01  Resize mode passes every unbound key to the pane below; in Recast it edits the request
- Severity: major
- Screen: mode-resize   Sizes: all (checked 120x40; same code path at every size with a split)
- Evidence: `mode-resize/120x40__recast-letters-typed-in-mode.txt`: after `F8 r` on a Recast item and the keys `x y z`:
  ```
   Recast  1 xyzGET /account •  to http://127.0.0.1:9002
  ━ ▸ Request · 267 B · auto length ━━━━━━━━ brief  raw  hex ━┃─ Response ───
    1▎xyzGET /account HTTP/1.1                                ┃
   Resize panes · 50/50 % │ Intercept off      ←→ move · o turn · 0 reset · Esc done
  ```
  `shell/app_quick.rs:1115` (`_ => return false` in `resize_handle`): anything the mode does not know falls through to the tool. In the read-only exchange the same keys give a `Read-only message` toast that only appears after leaving the mode.
- Skill: Input, Focus, and Editing › Modal dialog ("Route input only to the modal"); Anti-Patterns › Global mnemonic shortcuts consume text input (inverse case: a mode leaks typing).
- Change: while the bar reads `Resize panes`, a key that is not one of the mode's keys does nothing to the pane (at most a short hint naming the mode's keys). The request is never changed from inside the mode.
- Acceptance: `Space r` on a Traffic row, `Alt+Shift+R`, `F8 r`, `x y z`, `Esc`: the header still reads `Request · 264 B`, no `•` on the tab.
- Bucket: fix now
- Files: `shell/app_quick.rs`
- Verified by: live run

### QUICK-02  Help opened inside Mark rows or Resize lists the list's keys as "Here" and the mode's keys as "not active"
- Severity: major
- Screen: ovl-help (from mode-mark-rows, mode-resize)   Sizes: all
- Evidence: `ovl-help/120x40__opened-in-mark-rows-filter-mark.txt`:
  ```
  ┃ Here: global > proxy > history > list
  ┃ ── Elsewhere · not active in this pane ──
  ┃ Mark rows
  ┃   Mark or unmark row ···
  ┃   Clear marks ···
  ```
  and with the filter `comment` the same overlay lists `History table › Comment on history item … c` as active, while in the mode `c` clears the marks (pressed live: `Mark rows · 0 marked`). Same for Resize: `ovl-help/120x40__opened-in-resize-filter-resize.txt` puts `Resize panes` under Elsewhere. Cause: `app.rs:1416` builds the help source from `tool_chain()`, not from the chain in force (`mode_chain`, `shell/app_quick.rs:1137`).
- Skill: Input, Focus, and Editing ("a contextual help view").
- Change: help opened in a mode says `Here: … > mark rows` (or `resize panes`), leads with the mode's group, and does not list keys the mode has taken.
- Acceptance: `F8 m`, `F1`: the first group is `Mark rows` with `Space`, `Enter`, `a`, `c`; filter `comment` shows `Comment on history item` under Elsewhere or with its "taken here" mark. `F8 r`, `F1`: first group `Resize panes`.
- Bucket: fix now
- Files: `app.rs` (`help_source`), `help.rs`
- Verified by: live run

### QUICK-03  The palette finds nothing useful for `help` or `event`
- Severity: major
- Screen: ovl-palette   Sizes: all
- Evidence (live, 120x40, `Ctrl+P` then the word):
  ```
  › help
  ▸ Target: Expand everything below site map item      * in Site map
    Target: Collapse the whole site map
    Proxy: Toggle history filter: only with parameters
  › event
  ▸ Scanner: Reveal insertion points                   F9  Alt+G
    Apprentice: Previous Apprentice view
  ```
  The help action is titled `Application: Show keyboard shortcuts` (found by `keys`, second row, and `shortcut`); the Space menu's `event log` row is `Navigation: Go to Dashboard (tool 1)` (`action.rs:666`). The palette is the route the status row pins (`^P palette`) and the help overlay's own no-match line sends people to; `?`/`F1` are in no footer. Matcher: `palette.rs:53-61` (scattered subsequence).
- Skill: Input, Focus, and Editing ("discoverable"; command palette as the expert route); Visual Hierarchy and Accessibility (meaningful labels).
- Change: typing `help` puts `Show keyboard shortcuts` first; typing `event` or `log` offers the event log row; a word a menu uses for a row finds that row's action.
- Acceptance: `Ctrl+P help` → first row `Application: Show keyboard shortcuts  ?  F1`. `Ctrl+P event` → first row is the Dashboard / event log action.
- Bucket: fix now (search words on existing entries; no new chord). The lens-versus-classic wording of the titles themselves is CONV-11 (owner).
- Files: `palette.rs`, `action.rs`
- Verified by: live run

### QUICK-04  At 80 columns the Mark rows bar drops `Enter act` and keeps `M-; menu`
- Severity: minor
- Screen: mode-mark-rows   Sizes: 80x24
- Evidence: `mode-mark-rows/80x24__marks-2.txt` last row: ` Mark rows · 2 marked │ Intercept off         Space mark · M-; menu · Esc leave`; at 120: `Space mark · Enter act · a all · c clear · M-; menu · Esc leave`. `ui/status_bar.rs:1219-1236` (`kept_tail` keeps the menu and the way out; `act` gives way). The mode exists to act on the marks; `Enter` works at 80 (live: `Act on 1 marked` opened).
- Skill: Input, Focus, and Editing ("Show a short footer for currently available actions"); Responsive Behavior (content priorities).
- Change: at 80 columns the bar reads `Space mark · Enter act · Esc leave` once something is marked; `M-; menu`, `a all`, `c clear` give way first.
- Acceptance: 80x24, `F8 m`, `Space`: the last row contains `Enter act`.
- Bucket: fix now
- Files: `ui/status_bar.rs`
- Verified by: capture + live run

### QUICK-05  `Enter` with nothing marked looks dead; its message arrives after the mode is left
- Severity: minor
- Screen: mode-mark-rows   Sizes: all
- Evidence: `mode-mark-rows/80x24__enter-nothing-marked.txt` last row after `F8 m`, `Enter`: ` Mark rows · 0 marked │ Intercept off         Space mark · M-; menu · Esc leave` (no change). After `Esc`: ` 19/20 │ Intercept off      Nothing marked · Space marks a row`. The toast (`shell/app_quick.rs:1030`) is hidden because the mode bar owns the row; it later showed over an unrelated menu (`Traffic │ … Nothing marked · Space marks a row` under `Act on 1 marked`). The same hiding delayed `Read-only message` in QUICK-01.
- Skill: Input, Focus, and Editing ("Keep essential instructions visible"); CONV-17 (never silent).
- Change: a message raised inside a mode is shown at once in the mode bar's right part (in place of the hints, like every other toast) and does not reappear after it is stale.
- Acceptance: `F8 m`, `Enter`: the last row shows `Nothing marked · Space marks a row` immediately; after 4 s the hints return; `Esc` shows no toast.
- Bucket: fix now
- Files: `ui/status_bar.rs`, `shell/app_quick.rs`
- Verified by: live run

### QUICK-06  A refused Space-menu row says only `not here`
- Severity: minor
- Screen: ovl-space-menu, ovl-prompt-line   Sizes: all
- Evidence: `ovl-space-menu/120x40__pipe-not-here.txt` last row: ` Space │ Intercept off      pipe to shell… · not here`; live `Space z` → `cast a check… · not here`. `shell/app_quick.rs:28` (`NOT_HERE`). The Act rows are looked up in the selection's context menu, which already has a reason per row. The toast replaces `letter run · Esc close`, and it stayed over the next prompt's `Enter go · Esc cancel` (live: `Go to id │ Intercept off … pipe to shell… · not here`).
- Skill: Input, Focus, and Editing (footer for currently available actions). CONV-07 local-fix part and CONV-17; GLOBAL-04 covers the reason shown in the row before the key is pressed.
- Change: the message gives the reason the context menu gives (for example `cast a check… · focus a request first`, `pipe to shell… · select bytes first`), and it is cleared when another overlay opens.
- Acceptance: `Space v` on a Traffic row: the last row names what to do; `Space v` then `Right Down Down Down Enter`: the prompt's last row reads `Enter go · Esc cancel`.
- Bucket: fix now
- Files: `shell/app_quick.rs`
- Verified by: live run

### QUICK-07  The Go menu does not say what any place is
- Severity: minor
- Screen: ovl-go-menu (also the Go column of ovl-space-menu, menu-lens)   Sizes: all
- Evidence: `ovl-go-menu/80x24__open.txt`:
  ```
  ┃  Lenses                      Tools and pages         ┃
  ┃▸ Traffic              20     Recast, new item        ┃
  ┃  Held                  0     Ritual, new item        ┃
  ┃  Signals               0     Settings                ┃
  ┃                              Bench                   ┃
  ┃  Learn                       nothing pinned          ┃
  ```
  Rows are a name and a count (`shell/app_quick.rs:142-230`). The Mode menu, drawn by the same widget, gives each row a description (`Mark rows   pick several, act on all`). A newcomer cannot tell from this screen that Held is the intercept queue, Signals the out-of-band and canary hits, Recast the resend editor, Ritual the payload attack, Transmuter the encoder, what a count of `0` next to Apprentice counts, or what `Bench · nothing pinned` is or how to pin. The Space menu's Act rows `recast` / `ritual` are the same words used as verbs.
- Skill: Visual Hierarchy and Accessibility (meaningful labels); owner's rule on witch names (no rename proposed).
- Change: each Go-menu row carries a few muted words after the name.
- Acceptance: `Ctrl+G` at 80x24: every lens and tool row has a gloss, nothing clipped; `Bench` empty state says how an item gets there.
- Bucket: needs owner decision (changes the menu's layout). Options: (a) a muted description column like the Mode menu (`Held  requests waiting for you`, `Recast  edit and resend`), dropped under about 70 columns; (b) one description line at the foot of the box for the row under the cursor; (c) leave to the tutorial. Recommend (a) from 100 columns and (b) below.
- Files: `shell/app_quick.rs`, `shell/quick_menu.rs`, `ui/quick_menu.rs`
- Verified by: capture

### QUICK-08  The same destination has a different letter in the Go menu and the Space menu
- Severity: minor
- Screen: ovl-go-menu, ovl-space-menu   Sizes: all
- Evidence (letters read from `.ansi`, bold underlined): Go menu `S[e]ttings`, `E[x]tensions`, `[R]ecast, new item`, `R[i]tual, new item` (`ovl-go-menu/120x40__open.ansi`); Space menu `[,] settings`, `[e]xtensions`, `[x] transmute…`, `[r]ecast`, `r[i]tual` (`ovl-space-menu/120x40__open.ansi`). So `e` is Settings in one menu and Extensions in the other, `x` is Extensions in one and Transmute in the other; `r`/`i` open a new empty item in one and send the selection in the other. Keymap: `keymap.md` `[go_menu]` and `[leader]` tables.
- Skill: Input, Focus, and Editing (expert shortcuts that improve repeated work).
- Change: one letter per destination across the two menus.
- Acceptance: the Settings and Extensions rows show the same key in `Ctrl+G` and `Space`.
- Bucket: needs owner decision (default letters are his). Options: (a) the Space menu's App column reuses the Go menu's letters where free; (b) the Space menu drops `settings`/`extensions` (the Go menu has them) and frees letters for `variables…`/`hooks…` (CONV-07); (c) leave. Recommend (b): it also settles CONV-07.
- Files: `assets/keymap.default.toml`, `shell/quick_menu.rs`
- Verified by: capture + live run (NO_COLOR and 16 colours show the same letters)

### QUICK-09  Help's "Here" is an internal breadcrumb and does not lead with the screen's main actions
- Severity: minor
- Screen: ovl-help   Sizes: all (worst at 80x24)
- Evidence: `ovl-help/80x24__open.txt`:
  ```
  ┃ Here: global > proxy > history > list
  ┃ History table
  ┃   Open Space menu ····
  ┃   Peek / close peek ····
  ┃   Sort history by next column ····
  ┗ ↓ 610 more ━━
  ```
  The footer's lead actions on this screen are `Enter open · ^G go to · ^R recast`. In help, `Enter` appears only as `Global · Navigation › Confirm` (filter `open` finds no "open the request" row; filter `confirm` finds it), and `Send to Recast` is under `Global · Message`, more than 30 rows down. `ui/help.rs:265` prints `chain_label`; groups from `help.rs:549-600`. The breadcrumb words (`proxy`, `history`, `list`) are keymap table names; the screen is called Traffic (CONV-11 for the wording).
- Skill: Input, Focus, and Editing ("contextual help view").
- Change: the first group under Here repeats what the footer offers on this screen, with the footer's verbs (`Open the request  Enter`, `Send to Recast  Ctrl+R`, …), before the sort and highlight rows.
- Acceptance: `?` on a Traffic row at 80x24: `Enter` and `Ctrl+R` rows are visible without scrolling; filter `open` shows a row for `Enter`.
- Bucket: fix now (help entries). Whether the breadcrumb shows lens names is CONV-11.
- Files: `help.rs`, `ui/help.rs`
- Verified by: capture + live run

### QUICK-10  The palette shows no count and no "more" cue
- Severity: minor
- Screen: ovl-palette   Sizes: all
- Evidence: `ovl-palette/80x24__open.txt`: 16 rows, bottom border plain `┗━━━…`, status row `Enter run · Esc close`. The list holds several hundred actions (help counts `610 more`); live, `End` jumps to `Navigation: Cancel or close`, `PgDn` pages, and nothing on screen says either exists or how many rows match. `ui/overlay.rs:219` (`render_palette`).
- Skill: Responsive Behavior (selected item and position visible); CONV-14 (one pair of scroll cues, local fix).
- Change: the palette's bottom border shows `↓ N more` / `↑ N above` like help, and the filter line shows `N of M` when a query is typed.
- Acceptance: `Ctrl+P`: the border reads `↓ … more`; `Ctrl+P intercept`: a count of matches is visible.
- Bucket: fix now
- Files: `ui/overlay.rs`, `palette.rs`
- Verified by: capture + live run

### QUICK-11  Resize bar names only `←→` although the active split may need `↑↓`, and never names `Tab`
- Severity: minor
- Screen: mode-resize   Sizes: 120x40, 200x60
- Evidence: `mode-resize/120x40__active.txt` last row: ` Resize panes · 47/53 % │ Intercept off      ←→ move · o turn · 0 reset · Esc done`. At this size Traffic has two boundaries (list│exchange and Request─Response); `tab` / `backtab` = `resize.next` / `resize.prev` and `up`/`down` are bound (`keymap.md` `[resize]`), the handler switches boundary (`shell/app_quick.rs:1079-1091`). The bar gives no sign a second boundary exists; the only cue is the heavy gutter.
- Skill: Input, Focus, and Editing (footer for currently available actions).
- Change: with more than one boundary the bar reads e.g. `←→ move · Tab next split · o turn · 0 reset · Esc done`, and the arrows shown match the active boundary's axis (`↑↓` on the request/response split).
- Acceptance: 120x40 Traffic, `F8 r`: `Tab` is in the bar; after `Tab` the bar shows `↑↓ move` and the percentage of that split.
- Bucket: fix now
- Files: `ui/status_bar.rs`
- Verified by: capture + code (the `Tab` switch itself was only run where one boundary exists)

### QUICK-12  Weak fuzzy matches are listed instead of "No matching actions"
- Severity: polish
- Screen: ovl-palette   Sizes: all
- Evidence: live `Ctrl+P tfc` → `Editor: Fix Content-Length`, `Navigation: Focus next pane`; `quit` → second row `Scanner: Scan the selection with a check (Quick Cast)`; `signals` → `Message: Save render image backend and protocol as default`. `palette.rs:53-61`. Titles also carry classic leftovers: `Go to Recast (tool 3)`, `Go to Dashboard (tool 1)` (`action.rs:666-674`), `Settings: Settings: Logging`.
- Skill: Visual Hierarchy and Accessibility (meaningful labels).
- Change: when at least one row matches at a word start, scattered-letter matches are not listed; `(tool N)` is not shown under the lens shell.
- Acceptance: `Ctrl+P signals` lists only rows containing the word.
- Bucket: fix now
- Files: `palette.rs`, `action.rs`
- Verified by: live run

### QUICK-13  Help spends its second line on an absolute path of the user's machine
- Severity: polish
- Screen: ovl-help   Sizes: all
- Evidence: `ovl-help/80x24__open.txt` row 4: `┃ Project example · …ui-audit/capA-main/data/temporary/20261124-004905-5850df95┃` (`ui/help.rs:244-257`, cut from the left). At 80x24 the header takes 4 of 21 body rows.
- Skill: Responsive Behavior (content priorities).
- Change: the line shows the project name only (`Project example · temporary`); the path stays in the project picker.
- Acceptance: `?` at 80x24: no `/` path in the overlay; one more shortcut row visible.
- Bucket: fix now
- Files: `ui/help.rs`
- Verified by: capture

### QUICK-14  Help's footer does not say how to scroll
- Severity: polish
- Screen: ovl-help   Sizes: all
- Evidence: `ovl-help/120x40__open.txt` last rows: `┗ ↓ 594 more ━━` and ` Traffic › Keyboard shortcuts │ … Esc close · ^P palette`. Arrows, PgUp/PgDn, Home/End and the wheel work (live) but there is no cursor row and no hint; printable keys type into the filter.
- Skill: Input, Focus, and Editing (footer).
- Change: the status row reads `↑↓ scroll · type to filter · Esc close · ^P palette`.
- Acceptance: `?`: the last row contains `scroll`.
- Bucket: fix now
- Files: `ui/status_bar.rs`
- Verified by: capture + live run

### QUICK-15  A prompt-line error has no mark besides colour and weight
- Severity: polish
- Screen: ovl-prompt-line   Sizes: all
- Evidence: `ovl-prompt-line/120x40__go-to-id-zero.ansi` row 39: `# 0    ids start at 1` with the message in bold `232;179;57` (warn); NO_COLOR live: `{b}  # {}0    {b}ids start at 1` (bold only, same weight as the `#` prompt). Toasts use a `! ` glyph for the same level (conventions 1.8). `ui/quick_menu.rs:682`.
- Skill: Visual Hierarchy and Accessibility ("Pair status colors with text or shape").
- Change: the message is led by `! ` as in toasts.
- Acceptance: `Space g 0 Enter` under NO_COLOR: `# 0    ! ids start at 1`.
- Bucket: fix now
- Files: `ui/quick_menu.rs`
- Verified by: capture + live run

### QUICK-16  At 200 columns a click where the lens chip sits opens the project dialog; the lens menu rows show two chords out of thirteen
- Severity: polish
- Screen: menu-lens   Sizes: 200x60 (chords: all)
- Evidence: `menu-lens/200x60__chip-click-opens-project.txt` (row 0 starts `◆ example :9001 │ proxy · …`; the same click that opens the lens menu at 80/120 opens `Open project`); `menu-lens/80x24__open.txt`: only `Go to Findings   Alt+Shift+F` and `Go to Recast     Alt+Shift+R` have a right column, the other rows none, although every row has a Go-menu letter. `app.rs:2453`. At 200 the rail replaces the menu, so nothing is lost; `shell.lens_menu` has no chord.
- Skill: Input, Focus, and Editing (mouse matches keyboard); stable roles across sizes.
- Change: the lens menu's rows show `Ctrl+G t` style hints, or none at all, consistently.
- Acceptance: click the lens chip at 120x40: every row or no row has a right column.
- Bucket: needs owner decision (which form; it shows chords). Options: (a) show the Go-menu path on each row; (b) no chords in this menu; (c) leave. Recommend (b).
- Files: `app.rs`
- Verified by: capture

## Noticed, left alone

- GLOBAL-04 confirmed in 16 colours too: unavailable rows are bright black with an underlined (not bold) key (`a02-16`: `{u|90}z{|90} cast a check…`); the key is still underlined, which reads as "runs".
- CONV-07 confirmed: `variables…`, `hooks…` have no letter; arrows + `Enter` open them (live: `Variables · http://127.0.0.1:9002`).
- Unlisted and classic-only letters in the Go menu (`z`, `d`, `p`, `o`, `w`) are swallowed silently under the lens; acceptable.
- `F1` over the Go or Mode menu replaces the menu with help for the screen below; `F1` in the palette does nothing.
- Marks are dropped without a word when `Esc` leaves Mark rows (`+` rows gone after leaving, 80x24 live).
- On the cursor row under NO_COLOR the run letter differs from the rest of the row only by underline (`{bur}r{br}ecast`).
- Empty project: `No response selected / Select one in HTTP history` (classic name, CONV-10) in `ovl-space-menu/120x40__empty-project.txt`; that file actually shows the Go to id prompt, not the Space menu.
- `ovl-prompt-line/80x24__pipe-empty.txt` last row carries `The menu changed · click the row again` (GLOBAL-07) over the prompt's hints.

## Could not verify

- `Tab` between two boundaries in Resize mode at 120/200 columns (QUICK-11 rests on the keymap, the handler and the capture).
- Pipe-to-shell and Set-variable prompts beyond the existing captures (running state, name errors).
- Kitty-only chords; real pointer hover on quick-menu rows.
- Light theme rendering of the run letters.

## Extra captures taken

- `ovl-help/120x40__opened-in-mark-rows-filter-mark` (.txt/.ansi)
- `ovl-help/120x40__opened-in-resize-filter-resize`
- `ovl-mode-menu/120x40__nocolor`
- `mode-mark-rows/80x24__enter-nothing-marked`
- `mode-resize/120x40__recast-letters-typed-in-mode`
