# Group 9: Transmuter and Comparer (`transmuter`, `transmuter-menu`, `comparer`, `comparer-menu`)

Auditor tag `g09`, instances `a09-t` (truecolor) and `a09-n` (NO_COLOR), binary `hexe-before`, lens shell.
Paths are relative to `crates/hexe-tui/src/` unless they start with `captures/` or `docs/`.

## Summary

- Both tools are sound at 80x24, 120x40 and 200x60: nothing is clipped or broken, hostile bytes are escaped everywhere, focus survives NO_COLOR.
- Transmuter's weak spot is the editable output: after Smart decode the caret sits in the decoded text, a typed key changes it, the title still calls it the transform's result, and the next change upstream discards the edit with no notice.
- Comparer's weak spots are the diff itself (the two sides are not aligned row for row, and the halves differ by one column so even identical items wrap differently) and the missing way back from an item to the request it came from.
- Removing things is uneven: Transmuter's `✕` and both tools' Clear act at once with no undo; Comparer's Remove, Clear and Swap have no key, and `Del` on an item does nothing and says nothing.
- 19 findings: 3 major, 13 minor, 3 polish; 12 fix now, 7 need an owner decision. No blocker.

## Works well, leave alone

- Transmuter's empty state (`Nothing to decode yet / Type or paste text here / Alt+Shift+D sends a selection from any message`) and the chips `Decode as ▾  Encode as ▾  Hash with ▾  Smart decode` tell a newcomer what the tool is without the name (`transmuter/80x24__empty.txt`).
- The chain reads top to bottom with the transform and size in each title (`Output 2 · Base64 encode · 16 B`); the failed step says what failed and the ones below say `Waiting for the step above` (`transmuter/120x40__error.txt`).
- Control characters in decoded output are escaped: `\x1b[31;1mRED\x1b[0m … \x1b]0;TITLE\x07 … \x7f c1\x9b`; no OSC in any `.ansi` (`transmuter/80x24__hostile-ansi.txt`). Same in Comparer (`comparer/80x24__hostile-ansi.txt`), including `\u{202e}` and `\u{200d}`.
- The JWT view (header, payload, `exp … · expired`, `! alg is "none"` notes), and its read-only toast (`transmuter/120x40__jwt-view.txt`).
- `Send to the input` is one undo step (checked live: `Ctrl+Z` in the Input restored the 16 B value and every output).
- Menu rows that cannot act say why (`Send to the input   this is the input`, `Cut   nothing selected`).
- `▲ 3 more above` when the stack does not fit, with the focused panel kept in view (`transmuter/80x24__chain-6-panels-window.txt`).
- Comparer: word-level marks inside changed lines; Modified is underlined at every colour depth and one-sided changes are reversed without colour, so the diff reads in NO_COLOR (`comparer/80x24__nocolor-diff-words.ansi`: `id=^[[1;4;7m17`, `^[[4m; old=1`).
- Comparer's stepper (`◂ 1/17 ▸ Removed`), which names the kind of the current difference in text, re-aligns both sides on each step and stops with `Last difference` (checked live).
- Diff titles name what is on screen (`Item 1 diff · #1 · 287 B`); the two newest items are picked on send, so two sends and `Alt+W` give a diff.
- The uncompared state names the live keys (`Alt+W words · Alt+B bytes`), `Comparing…` and `Identical` chips, the `coarse` chip with the `!` toast.
- Synced scrolling by wheel and `PgUp/PgDn` (checked live), while caret keys move one side only.

## Findings

### TRANSMUTER-01  A hand-edited output still claims to be the transform's result, and the edit is discarded without a word
- Severity: major
- Screen: transmuter   Sizes: all
- Evidence: `captures/before/transmuter/120x40__output-hand-edited.txt` (after paste, `Alt+S`, typing `xyz`):
  ```
  ━ ▸ Output 1 · Base64 decode · 14 B ━━━
   xyzHello world
  ```
  The input is still `SGVsbG8gd29ybGQ=` (decodes to 11 B). Then `Shift+Tab`, `End`, one space in the Input: Output 1 is `Hello world · 11 B` again, no toast, and `Ctrl+Z` in Output 1 does not bring `xyz` back (live). Smart decode moves focus to the last output (`tools/transmuter/mod.rs:754`), an edit there sets the panel `Ready` (`mod.rs:923-925`), the title is built from the transform above only (`tools/transmuter/render.rs:139-162`), a recompute replaces the bytes with `set_bytes` (`mod.rs:235-239`).
- Skill: Visual Hierarchy and Accessibility (meaningful labels); State and Async Work (a result must not silently replace newer state); Input, Focus, and Editing (durable feedback).
- Change: editable outputs stay (accepted in `docs/ux/transmuter.md` §8.3). An output whose bytes no longer equal its transform's result says so in its title (`Output 1 · Base64 decode · edited · 14 B`). When a change above replaces an edited output, a toast says it (`Output 1 edit replaced · the input changed`).
- Acceptance: paste `SGVsbG8gd29ybGQ=`, `Alt+S`, type `x`: the Output 1 title contains `edited`. `Shift+Tab`, type a space: the title loses `edited` and the status row shows the "edit replaced" toast.
- Bucket: fix now
- Files: `tools/transmuter/mod.rs`, `tools/transmuter/render.rs`
- Verified by: live run

### COMPARER-01  The two sides of a diff are not aligned row for row
- Severity: major
- Screen: comparer   Sizes: all
- Evidence: `captures/before/comparer/120x40__diff-words-similar.txt`:
  ```
   Content-Length: 117                 │ Content-Length: 114
                                       │ X-Debug: 1
   {"id":42,"account":"acme-42",…"cust│
   omer","since":"2025-03-14"}         │ {"id":43,"account":"acme-43",…"adm
  ```
  One added header puts every later line one row lower on the right. With 60-line items the same (live: `line 6 …` sat opposite `inserted line`, and every later line one row off). `PgUp` to the top then leaves `line 1` opposite `line 2` (live). Each side is an independent editor scrolled to the current difference (`tools/comparer/mod.rs:181-250`, `:727-745`).
- Skill: visual-catalog.md › Diff Presentation › Side-by-Side (unchanged lines sit opposite each other); Choose the Layout from the Work.
- Change: equal lines sit on the same row on both sides; a line present on one side only has a blank filler row on the other.
- Acceptance: compare two items that differ by one inserted line; in the capture every unchanged line has the same row number in both panes, before and after `Alt+→` and `PgUp`.
- Bucket: needs owner decision (changes how the diff panes are drawn: they stop being plain editors of the raw bytes). Options: (a) filler rows for one-sided lines, wrap decided per aligned line pair; (b) keep raw editors and only re-align on each step, as now, plus a visible `aligned at difference n` cue; (c) add a unified inline view as a third chip next to Text/Hex. Recommend (a).
- Files: `tools/comparer/render.rs`, `tools/comparer/mod.rs`, editor overlay code
- Verified by: live run

### COMPARER-02  No way from an item back to the request it came from
- Severity: major
- Screen: comparer, comparer-menu   Sizes: all
- Evidence: `captures/before/comparer/120x40__two-items-uncompared.txt` (`#2  418 B  200 OK  Proxy #7 · response`); `captures/before/comparer-menu/120x40__list-menu-open.txt` (rows: Compare words, Compare bytes, Swap, Remove item, Clear Comparer); `.` on the list opens that same menu with no pivot section (live); `captures/before/comparer/120x40__space-menu-on-list.txt` (`recast  not here`, `ritual  not here`). An item keeps only a label string (`tools/comparer/mod.rs:150-155`), and Comparer has no `graph_node`.
- Skill: Choose the Layout from the Work (path to details). Owner's rule: pivot in few steps, no copy-paste. Also CONV-11 (the label says `Proxy #7` where the screen says Traffic).
- Change: an item that came from a stored exchange offers `Show in Traffic` and the send rows (`Send to Recast`, `Send to Ritual`) in its menu and through `.`; a pasted item shows them unavailable with the reason `pasted text`.
- Acceptance: send a Traffic response to Comparer, go to Comparer, `.`: the menu is titled with the item and has `Show in Traffic`; `Enter` on it lands on that Traffic row.
- Bucket: fix now (menu rows, no new chord)
- Files: `tools/comparer/mod.rs` (item keeps its source id; `graph_node`, `list_menu`), `tools/comparer/actions.rs`
- Verified by: live run

### COMPARER-03  The right half is one column narrower, so identical text wraps differently
- Severity: minor
- Screen: comparer   Sizes: 80x24, 120x40
- Evidence: `captures/before/comparer/120x40__identical-same-item.txt` (the same item on both sides):
  ```
   Content-Security-Policy: default-src 'none'; style-src 'sel│ Content-Security-Policy: default-src 'none'; style-src 'se
   f'; img-src 'self'; …                                      │ lf'; img-src 'self'; …
  ```
  and the body takes 2 rows left, 3 right. The `│` separator is carved from the right half only (`tools/comparer/render.rs:76-77,107-115`).
- Skill: Responsive Behavior; visual-catalog.md › Diff Presentation.
- Change: both diff panes (and both lists) have the same text width at every terminal width.
- Acceptance: compare an item with itself at 80x24 and 120x40: the two panes are identical line for line.
- Bucket: fix now
- Files: `tools/comparer/render.rs`
- Verified by: capture

### COMPARER-04  Remove, Clear and Swap have no key; `Del` on an item is silent; Clear cannot be undone
- Severity: minor
- Screen: comparer, comparer-menu   Sizes: all
- Evidence: `Del` on a focused list row: nothing changes and no toast (live; the status row kept `M-W words · … · Space menu`). `assets/keymap.default.toml:622-624` (`"comparer.swap" = []`, `"comparer.remove" = []`, `"comparer.clear" = []`). Clear resets the whole tool (`tools/comparer/mod.rs:670-680`); up to 50 items go, with no confirm and no undo. The Space menu on the list has none of the three (`captures/before/comparer/120x40__space-menu-on-list.txt`).
- Skill: Input, Focus, and Editing › Destructive action; conventions.md §1.1 (`Del` deletes the selected thing behind a confirm) and CONV-17 (never silent).
- Change: the list tells the user how to remove an item, and Clear is either confirmed or undoable.
- Acceptance: on a list row the footer or a toast after `Del` names the way to remove the item; after Clear, either a dialog was shown or one key brings the items back.
- Bucket: needs owner decision (default chords). Options: (a) `Del` removes the picked item (no confirm, items are copies; toast `Removed #3`), Clear gets a Cancel-default confirm stating the count; (b) keep the three unbound but make `Del` toast `Alt+M › Remove item`, and add `Remove item` / `Clear` to the Space menu's Act column; (c) leave. Recommend (a).
- Files: `assets/keymap.default.toml`, `tools/comparer/mod.rs`
- Verified by: live run

### COMPARER-05  After the pick changes, the old diff stays with nothing saying it is stale
- Severity: minor
- Screen: comparer   Sizes: all
- Evidence: live, after `Down` in list 1 with a diff on screen:
  ```
  ━ ▸ Item 1 · #2 ━━━━━━━━━━━━━│─ Item 2 · #2 ───
    Compare: Words  Bytes    ◂  5/5  ▸  Modified    Text  Hex
  ─ Item 1 diff · #1 · 177 B ──│─ Item 2 diff · #2 · 186 B
  ```
  The lists say #2 and #2, the diff is #1 against #2, the stepper is still live. `move_pick` (`tools/comparer/mod.rs:464-475`) does not touch `shown`.
- Skill: State and Async Work (state on screen must match the selection); Input, Focus, and Editing (footer for available actions).
- Change: when the picks differ from the compared pair, the bar says so and names the key: `Showing #1 and #2 · Enter compares #2 and #2`.
- Acceptance: compare, `Down`: the bar row contains `Enter compares`; `Enter`: it is gone.
- Bucket: fix now
- Files: `tools/comparer/render.rs` (bar), `tools/comparer/mod.rs`
- Verified by: live run

### COMPARER-06  `Enter` compares, but no footer, help row or empty state says so
- Severity: minor
- Screen: comparer   Sizes: all
- Evidence: list footer `M-W words · ^G go to · F8 mode · M-B bytes · ^P palette · Space menu` (live, 120x40); `Enter` ran a word compare (`Items are identical`, live). Handled as `Action::Confirm` in `tools/comparer/mod.rs:816`; the hint set is `COMPARE_HINTS` (`mod.rs:1066-1082`).
- Skill: Input, Focus, and Editing (short footer for currently available actions); conventions.md §1.1 (`Enter` on a list row).
- Change: with two or more items the list footer leads with `Enter compare`.
- Acceptance: two items, list focused, 80x24: the status row contains `Enter compare`.
- Bucket: fix now
- Files: `tools/comparer/mod.rs`
- Verified by: live run

### COMPARER-07  The empty state names an action but no key for it
- Severity: minor
- Screen: comparer   Sizes: all
- Evidence: `captures/before/comparer/80x24__empty.txt`: `Use Send to Comparer on two messages / Or paste text here`. `comparer.send_to` has no global binding; the route is `Space` (or `Alt+;` in an editor) then `d` (journeys.md J1 step 6). Text at `tools/comparer/mod.rs:77-83`.
- Skill: Input, Focus, and Editing (discoverable next step); CONV-10.
- Change: the second line names the live route, e.g. `Space then d on a row, or Alt+; then d in a message, sends it here`.
- Acceptance: fresh Comparer at 80x24: the empty state contains a key.
- Bucket: fix now
- Files: `tools/comparer/mod.rs`
- Verified by: capture

### COMPARER-08  List rows of similar items cannot be told apart
- Severity: minor
- Screen: comparer   Sizes: all
- Evidence: `captures/before/comparer/120x40__diff-words-similar.txt`:
  ```
   ▸ #1  177 B  200 OK  Pasted
     #2  186 B  200 OK  Pasted
  ```
  and at 80x24 two responses read `200 OK  Proxy #1 · resp…` / `200 OK  Proxy #2 · resp…` with the source cut (`comparer/80x24__hostile-ansi.txt`). Two responses to the same endpoint, the J1 case, differ only by number and size. Preview is the first line only (`tools/comparer/mod.rs:274-297`).
- Skill: Visual Hierarchy and Accessibility (meaningful labels); State and Async Work (stable identity).
- Change: a response row shows what it answers and when: `#2  418 B  200  GET /search?q=…  Traffic #7  13:46:10`; the source is cut last, not first.
- Acceptance: send two responses of the same path: the two rows differ in at least one visible field other than `#n` and size at 80x24.
- Bucket: fix now
- Files: `tools/comparer/mod.rs`, `tools/comparer/render.rs:340-438`, the senders' labels
- Verified by: capture

### COMPARER-09  Two copies of the same list to pick two items
- Severity: minor
- Screen: comparer   Sizes: all (costs most at 80x24: 6 of 22 rows, each half 38 cells)
- Evidence: `captures/before/comparer/80x24__two-items-uncompared.txt`:
  ```
   ▸ #1  287 B  GET /search?q=hexe&sort=n…│   #1  287 B  GET /search?q=hexe&sort=…
     #2  418 B  200 OK  Proxy #7 · respon…│ ▸ #2  418 B  200 OK  Proxy #7 · respo…
  ```
  The coordinator read this as a duplicate. The only cue is the `▸` and the titles `Item 1 · #1` / `Item 2 · #2`; the Item 2 empty state has to explain it (`Both lists show every item`). CONV-19 notes the unfocused `▸` next to the focused title's `▸` here.
- Skill: Choose the Layout from the Work (stable panel roles, keep needed data in view); app-patterns.md › Persistent Context ("avoid squeezing panels into a viewport where no value is readable").
- Change: to be decided.
- Acceptance: a first-time user can say which two items will be compared without reading the titles.
- Bucket: needs owner decision (whole layout; the two-list model is deliberate, `docs/ux/comparer.md` §1). Options: (a) one full-width list with a `1` and a `2` mark column, keys to set each; (b) keep two lists, replace `▸` by `1`/`2` in the pick column and give the lists headers `Pick item 1` / `Pick item 2`; (c) leave. Recommend (b) now.
- Files: `tools/comparer/render.rs`, `tools/comparer/mod.rs`
- Verified by: capture

### COMPARER-10  Removed and Added differ by hue only in colour, and the legend is dropped at 80 columns
- Severity: minor
- Screen: comparer   Sizes: all (legend: 80x24)
- Evidence: `captures/before/comparer/120x40__diff-words-similar.ansi` bar row: `48;2;244;112;103m Removed ^[[48;2;95;184;108m Added` (background only); Modified adds underline. `captures/before/comparer/80x24__diff-words.txt`: bar ends at `Text  Hex`, no legend. The current difference is drawn in the selection style (`1;4m … 48;2;51;65;90m117`), so its own kind colour is gone and only the bar chip names it. `theme/mod.rs:309-333`.
- Skill: Visual Hierarchy and Accessibility › "Pair status colors with text or shape"; visual-catalog.md › Diff Presentation (`-` / `+` markers).
- Change: a one-sided change carries a shape as well as a hue.
- Acceptance: truecolor capture at 80x24: a removed run and an added run can be told apart in the `.txt` file.
- Bucket: needs owner decision (look). Options: (a) a one-cell gutter with `-`, `+`, `~` on rows that hold a difference; (b) keep as is, since a removed run exists only on the left and an added one only on the right, and keep the legend at 80 columns by shortening it (`Mod Rem Add`); (c) leave. Recommend (a) together with COMPARER-01, else (b).
- Files: `theme/mod.rs`, `tools/comparer/render.rs`
- Verified by: capture

### COMPARER-11  Hex comparison loses the ASCII column below 200 columns
- Severity: minor
- Screen: comparer   Sizes: 80x24 (by width), 120x40
- Evidence: `captures/before/comparer/120x40__diff-hex.txt`:
  ```
   00000000  47 45 54 20 2f 73 65 61  72 63 68 3f 71 3d 68 65›│ 00000000  48 54 54 50 2f 31 2e 31  20 32 30 30 20 4f 4b 0›
  ```
  The 16th byte is cut on the right side and there is no ASCII column; at 200x60 the full row with `|a beta gamma.lin|` is shown (live). CONV-04 names the same cut in the shared hex view.
- Skill: Responsive Behavior (constraints and content priorities).
- Change: where 16 bytes and ASCII do not fit, the hex view shows 8 bytes per row with ASCII, never a half byte.
- Acceptance: `Alt+T` at 120x40 and 80x24: every row ends with an ASCII column and no `›`.
- Bucket: fix now (the hex view belongs to group 18's editor; coordinate)
- Files: `editor/*` (hex layout), `tools/comparer/mod.rs:299-309`
- Verified by: capture, live run for 200 columns

### TRANSMUTER-02  `Clear Transmuter` wipes the typed input and the chain at once, with no undo
- Severity: minor
- Screen: transmuter, transmuter-menu   Sizes: all
- Evidence: `captures/before/transmuter/120x40__after-clear-and-undo.txt` (menu › Clear Transmuter, then `Ctrl+Z`): the Input is still empty, status row `Transmuter cleared`. `tools/transmuter/mod.rs:859-863` replaces the whole state. The spec protects typed Input against Send to Transmuter (`docs/ux/transmuter.md` §8.3) but not against Clear. The row sits last in the panel menu, directly under `Line wrap`.
- Skill: Input, Focus, and Editing › Destructive action (confirmation proportional to reversibility).
- Change: a cleared Transmuter can be brought back, or Clear asks first.
- Acceptance: type text, apply a transform, Clear, `Ctrl+Z`: the text and the output are back; or a Cancel-default dialog named `Clear Transmuter?` appeared.
- Bucket: needs owner decision. Options: (a) Clear is one undo step of the Input and the chain is kept for it; (b) Cancel-default confirm when the Input is not empty (`2 steps and 16 B of input are removed`); (c) leave. Recommend (a).
- Files: `tools/transmuter/mod.rs`
- Verified by: live run

### TRANSMUTER-03  `✕` and `Remove transform` drop every panel below without saying so
- Severity: minor
- Screen: transmuter, transmuter-menu   Sizes: all
- Evidence: live, six panels, focus Output 3, menu › `Remove transform`: Outputs 3, 4 and 5 are gone, no toast, `Ctrl+Z` does nothing. Menu row text `Remove transform` (`captures/before/transmuter-menu/120x40__panel-menu-output-5.txt`); `tools/transmuter/mod.rs:833-857` truncates to the owner panel and toasts only when there is nothing to remove.
- Skill: Input, Focus, and Editing › Destructive action (exact target and consequence).
- Change: the menu row states the reach (`Remove this step and 2 below`), and removal is confirmed in the status row (`Removed 3 steps`).
- Acceptance: build Input + 3 outputs, focus Output 1, open the menu: the row reads `… and 2 below`; `Enter`: toast `Removed 3 steps`.
- Bucket: fix now
- Files: `tools/transmuter/mod.rs`
- Verified by: live run

### TRANSMUTER-04  A step in the middle cannot be removed or moved
- Severity: minor
- Screen: transmuter   Sizes: all
- Evidence: same run as TRANSMUTER-03; picking a different transform on a panel also replaces everything below (`tools/transmuter/mod.rs:760-791`, `self.panels.truncate(i + 1)`). To change step 2 of 5 the user redoes steps 3 to 5 by hand.
- Skill: Choose the Layout from the Work (edit structured data: keep editing state).
- Change: to be decided.
- Acceptance: with a chain A, B, C, removing or replacing B keeps C.
- Bucket: needs owner decision (changes the stack model in `docs/ux/transmuter.md` §2). Options: (a) removing or replacing a step keeps the steps below and recomputes them; (b) as now, plus `Move step up / down` rows; (c) leave, with TRANSMUTER-03's wording. Recommend (a).
- Files: `tools/transmuter/mod.rs`
- Verified by: live run

### TRANSMUTER-05  The panel menu does not say which panel it acts on, and the focus mark disappears while it is open
- Severity: minor
- Screen: transmuter-menu   Sizes: all
- Evidence: `captures/before/transmuter-menu/120x40__panel-menu-output-5.txt`: the menu covers Outputs 2 to 5, has no title, and all six panel rules are light (`─ Output 5 · …` instead of `━ ▸ Output 5 · …`); after `Esc` the heavy rule is back (live). `focused = cx.show_focus && …` (`tools/transmuter/render.rs:226`). Same in `comparer-menu/120x40__list-menu-open.txt`. This differs from conventions.md §1.2, which says menus dim nothing: the focused pane's own mark is removed.
- Skill: Input, Focus, and Editing › Modal dialog; Destructive action (exact target); CONV-20.
- Change: the menu is titled with the panel it acts on (`Output 3 · URL encode`; in Comparer `Item 1 · #3`).
- Acceptance: `Alt+M` on Output 3: the menu's top border names Output 3.
- Bucket: fix now
- Files: `tools/transmuter/mod.rs:1051-1128`, `tools/comparer/mod.rs:880-964`
- Verified by: live run

### TRANSMUTER-06  With four or more steps at 80x24 the input is off screen and nothing sums up the chain
- Severity: polish
- Screen: transmuter   Sizes: 80x24
- Evidence: `captures/before/transmuter/80x24__chain-6-panels-window.txt`: ` ▲ 3 more above`, then Outputs 3 to 5; every panel repeats the row `Text  Hex   Decode as ▾  Encode as ▾  Hash with ▾  Smart decode`, so a panel shows 4 text rows of 6.
- Skill: Responsive Behavior (collapse secondary content, keep the needed data in view).
- Change: to be decided.
- Acceptance: at 80x24 with five steps the user can read the whole chain's step names without scrolling.
- Bucket: needs owner decision (layout). Options: (a) the `▲ n more above` row lists the hidden steps (`▲ Input › Base64 decode › URL encode`); (b) only the focused panel shows the bar; (c) leave. Recommend (a).
- Files: `tools/transmuter/render.rs`
- Verified by: live run

### TRANSMUTER-07  The decode error quotes a byte value, not the character
- Severity: polish
- Screen: transmuter   Sizes: all
- Evidence: `captures/before/transmuter/120x40__error.txt`: `Base64 decode: invalid base64: Invalid symbol 33, offset 12.` for the input `@@ not base64 !!` (33 is `!`; the first bad byte a reader sees is `@` at 0). Reason string passed through at `tools/transmuter/mod.rs:702-706`.
- Skill: Visual Hierarchy and Accessibility (meaningful labels); conventions.md §1.7 (reason, then next step).
- Change: the reason reads in the user's terms: `Base64 decode: '!' at byte 12 is not base64`.
- Acceptance: the same input shows the quoted character and no trailing full stop.
- Bucket: fix now
- Files: `tools/transmuter/mod.rs` (or the core error's Display)
- Verified by: capture

### COMPARER-12  A stepped-to difference lands on the last visible row
- Severity: polish
- Screen: comparer   Sizes: all
- Evidence: `captures/before/comparer/120x40__step-to-far-diff.txt`: after `Alt+→` to 4/4 the changed line `line 50 alpha beta delta` is the bottom row of both panes, with ten more lines below it out of view.
- Skill: Responsive Behavior (keep the selected item visible, with context).
- Change: the current difference is shown with a few rows of context below it (about a third down the pane) when the item is long enough.
- Acceptance: the same steps: `line 50` is not on the pane's last row and `line 51` is visible.
- Bucket: fix now
- Files: `tools/comparer/mod.rs:181-250`
- Verified by: live run

## Noticed, left alone

- First-visit Tour box in Transmuter covers the top of the Input and its border carries a stray `▲` (`┏ Tour · Transmuter ━━━▲━━`), seen live at 120x40; CONV-18 and J1-f, group 17.
- At 80x24 the tip strip `brief folds headers. Alt+Z toggles wrapping.` takes 3 of 24 rows in Transmuter, where nothing is called brief (`transmuter/80x24__hostile-ansi.txt`); group 17.
- The toast after a compare (`✓ 17 differences · Alt+→ steps through`) spells the chord in full where the hint says `M-Right next`; already in CONV-01.
- While a toast is up the list footer (and its `Space menu` hint) is gone for 4 s after every send and compare; J1-d, group 1.
- Help in Transmuter lists `Insert Oracle payload` under Editor (`transmuter/120x40__help-here.txt`); group 18.
- The Space menu on a Comparer row offers `d compare with…`, which makes `Copy of #n` (`tools/comparer/mod.rs:1189-1200`); harmless, group 2.
- capE's "menus close on resize" was not seen; conventions.md already corrects it.

## Could not verify

- `ctrl+shift` chords (tmux); Alt fallbacks used throughout.
- Comparer's `Not compared / reason` state (needs an item over 8 MiB) and Transmuter's `Working on N` and `Empty result` states: code only (`tools/comparer/render.rs:479-508`, `tools/transmuter/render.rs:184-200`).
- 16-colour rendering of the diff marks: read from `theme/mod.rs:319-322` only; NO_COLOR was captured.
- Whether Comparer's `Del`-does-nothing also holds with a diff pane focused (there it reaches the read-only editor and toasts `Read-only message`, seen once live).
- Transmuter at 200x60 beyond the footer row; the existing 200x60 captures show no difference from 120x40 other than room.

## Extra captures taken

- `captures/before/transmuter/120x40__output-hand-edited`
- `captures/before/transmuter/80x24__chain-6-panels-window`
- `captures/before/transmuter/120x40__after-clear-and-undo`
- `captures/before/transmuter/120x40__jwt-view`
- `captures/before/transmuter/120x40__help-here` (taken with the JWT view behind it)
- `captures/before/transmuter-menu/120x40__panel-menu-output-5`
- `captures/before/comparer/120x40__diff-words-similar`
- `captures/before/comparer/120x40__space-menu-on-list`
- `captures/before/comparer/120x40__step-to-far-diff`
- `captures/before/comparer/80x24__nocolor-diff-words`
