# Group 13 — Findings (`findings`, `findings-menu`, `dlg-findings-confirm`, `dlg-findings-transfer`)

Auditor tag `g13-findings`, instance `a13-ex` (`--example`, stopped). Binary `hexe-before`. Paths are relative to
`crates/hexe-tui/src/` unless they start with `hexe-core/` or `captures/`. Captures are under `captures/before/`.

## Summary

1. The screen itself is sound: list │ detail │ viewer is the right shape for the work, it holds at 80x24, 120x40 and 200x60, focus is clear, the delete dialog and both empty states are good.
2. The pivot path is the weak part. Findings never answers `Send to Recast` / `Send to Ritual`, so `Ctrl+R` on a finding, on its Evidence row and in the evidence viewer says `Nothing to send`, although the viewer holds the exact request bytes and the target.
3. One working path exists and was missed in J2: for a finding made **from a Traffic row**, `.` → `→ the request behind this finding` → `Enter` puts the request in Recast. For a finding made **from a scan issue** that row is absent, so there is no path at all. The cause is one string format (FINDINGS-01).
4. A scan-issue finding drops what the check knows: description, remediation, severity and tags are all left empty/Info although core has a ready `Issue::to_finding_draft` that nothing calls.
5. Smaller: at 80x24 the selected status/severity chip can be clipped out of the row; the inline field does not scroll to the caret; `Tab` in a field drops the typing; setting CVSS overwrites a chosen severity.

Counts: 15 findings. blocker 1, major 4, minor 7, polish 3. Fix now 13, needs owner decision 2.

## Works well, leave alone

- Three stable panes with fixed roles; the viewer follows the detail row (Description/Risk/Remediation text or `Evidence n · Request │ Response`) and keeps its place over resize (`findings/{80x24,120x40,200x60}__focus-*`).
- Detail footer hints change with the selected row and are true in each state checked (`Enter menu · Right next · Left prev` on Status, `Enter metrics` on CVSS, `Enter close · Del clear` when open, `Enter open · Del remove` on Evidence, `Enter save · Esc cancel` in a field) (`mod.rs:144-205`, `:1018`).
- Detail chips mark the current value with brackets **and** bold (`[Draft]`, `[Info]`), so they read without colour (`findings/120x40__focus-detail-evidence-row.ansi` rows 4–5).
- CVSS 4.0: every metric is a row, `←/→` step the value, the vector and score update at once, the mouse can pick a value directly. Key and mouse are at parity (`findings/120x40__cvss-open-metric-row`).
- `Delete F-2?` dialog: target, consequence, Cancel default, `Del or Y deletes · Esc keeps it`; `Enter` keeps (checked live); status row `Findings › Delete F-2?` (`dlg-findings-confirm/*`).
- Empty and no-match states exist at all sizes and name the next key (`findings/{120x40,80x24}__empty`, `__filter-no-match`).
- `s` opens the status menu from the list and from Detail (checked live; capG's "no menu visible" was a capture artefact: `findings-menu/120x40__status-menu-list-live`).
- Hostile content: the `/ansi` body is escaped in the evidence viewer, 0 OSC in the `.ansi` files, ZWJ and combining marks in a pasted title become `·`, wide CJK is cut on a cell boundary with `…` and the pane border stays in place (`findings/*hostile-*`).
- Export: file is written `0600`, credentials masked by default and the toast says `redacted`; `~` is the instance's own home under `hx.sh` (wrote `/home/user/.cache/hexe-ui-audit/a13-ex/home/hexe-findings.md`, removed with the instance).
- Help overlay lists the list/detail bindings under `Here: global > findings > finding_list > list`.

---

## Findings

### FINDINGS-01  A finding made from a scan issue has no way back to its request
- Severity: blocker
- Screen: findings, findings-menu   Sizes: all
- Evidence: `findings-menu/120x40__pivot-scan-issue-finding.txt` (F-1, created with `Alt+F` on a scan issue):
  ```
   ▸ F-1    Info     Draft          Reflected input: un…      │
     ┏ Pivot · finding 01a20bd4-e246-7e89-b5ab-6b10aec0d301 ┓ │
     ┃  Evidence                                            ┃ │
     ┃▸ → open the finding                                  ┃ │
  ```
  The only row, `→ open the finding`, re-selects the row you are on (`mod.rs:1444-1448` sets focus to the list). The same menu for F-2 (made from a Traffic row) has a second row, `→ the request behind this finding`.
  Cause: `hexe-core/src/graph/derive.rs:1423-1441` adds that row only when `origin.history_row()` is `Some`. `hexe-core/src/findings/model.rs:248-272` accepts only a reference of the form `#N` (or `Proxy #N`). The Scanner writes the scan's `origin_ref` instead (`tools/scanner/mod.rs:1031-1036`), which exports as `Origin: Scanner scan:q-rKb4DwJRv6Q6/check:reflection-context/step:probe`. So `history_row()` is `None`, although the same function has the evidence row id in hand (`SourceExchange::History(HistoryId(txn))`, `:1032`) and the pinned evidence keeps it as `Exchange::source_history` (`hexe-core/src/findings/evidence.rs:187`).
- Skill: Choose the Layout from the Work (a path to details); owner decision 2 (pivot with few steps, no copy-paste).
- Change: a finding made from a scan issue offers its request in the pivot menu, like one made from a Traffic row.
- Acceptance: scan `q` on `/search`, `Alt+Shift+S`, `Tab`, `Alt+F`, `Ctrl+G` `f`, `.` → the menu lists a request row; `Enter` → toast `✓ Sent to Recast #1 …`, and Recast holds `GET /search?q=hexeRfx7Ctx…`.
- Bucket: fix now
- Files: `hexe-core/src/graph/derive.rs` (fall back to the first exchange evidence's `source_history`), or `tools/scanner/mod.rs` + `hexe-core/src/findings/model.rs` (a reference that names the row). FINDINGS-02 removes the dependence on the origin altogether.
- Verified by: live run + code

### FINDINGS-02  `Ctrl+R` says `Nothing to send` on a finding, its Evidence row and in the evidence viewer
- Severity: major
- Screen: findings   Sizes: all
- Evidence: live, last row in all three places: `2/2 │ Intercept off      Nothing to send · Alt+Shift+R goes to Recast`. The viewer at that moment shows the request (`findings/120x40__focus-viewer.txt`: `GET /api/v1/export?fmt=csv&from=2026-01-01 HTTP/1.1`).
  Cause: `Findings::dispatch` (`tools/findings/mod.rs:2399-2510`) has no arm for `Action::SendToRecast` / `Action::SendToRitual`, so the app's fallback runs (`app.rs:3846-3851`). Findings also has no `compare_source`. Every other tool that shows a request answers these itself: Traffic sends the selected row's record with `cx.request(AppRequest::SendToRecast { request, target })` (`tools/proxy/mod.rs:786-812`), as do Logger (`tools/logger/mod.rs:773-800`), Oracle (`tools/oracle/mod.rs:954`), Ritual results (`tools/ritual/mod.rs:1864`), Map (`tools/target/mod.rs:3660`). Findings has what it needs without a history lookup: the exchange evidence stores the request blob and the `target` (`hexe-core/src/findings/evidence.rs:172-179`) and the blob is already loaded for the viewer (`mod.rs:3151-3163`).
- Skill: Input, Focus, and Editing (a binding that does the same thing everywhere); owner decision 2.
- Change: `Ctrl+R` / the Ritual key on an Evidence row or in the evidence viewer opens that pinned request in Recast / Ritual (never sent). On the list row it uses the finding's first exchange evidence. With no exchange evidence the toast says so (`No request in this finding`).
- Acceptance: Findings, `Tab`, `End`, `Ctrl+R` → `✓ Sent to Recast #1 · Alt+Shift+R shows it`; the same from the viewer (`Enter` first) and from the list row.
- Bucket: fix now
- Files: `tools/findings/mod.rs` (dispatch; optionally `compare_source`)
- Verified by: live run + code

### FINDINGS-03  No menu row sends or opens the evidence request; the working pivot row does not say where it goes
- Severity: major
- Screen: findings-menu   Sizes: all
- Evidence: `findings-menu/120x40__viewer-menu.txt`:
  ```
  ┃▸ → open the finding                                  ┃
  ┃  Show evidence request                         Alt+← ┃
  ┃  Show evidence response                        Alt+→ ┃
  ┃  Copy                               nothing selected ┃
  ┃  Select all                                   Ctrl+A ┃
  ```
  `viewer_menu` (`mod.rs:3048-3081`), `detail_menu` (`:2996-3046`) and `list_menu` (`:2931-2966`) contain no Send to Recast / Ritual / Comparer and no "show in Traffic". The Space menu on a finding shows `recast  not here` / `ritual  not here` (live). The one row that works, `→ the request behind this finding` (`findings-menu/120x40__list-menu.txt`), opens the request in Recast (`findings-menu/120x40__after-pivot-request-behind.txt`: `✓ Sent to Recast #1`) but its label does not say Recast, and a request node elsewhere offers `→ Send to Recast / Ritual / Comparer` by name (`derive.rs:1101-1116`).
- Skill: Input, Focus, and Editing (footer and menu show the available actions); CONV-22 (main actions clickable).
- Change: the Evidence-row menu and the evidence viewer menu carry `Send to Recast`, `Send to Ritual`, `Send to Comparer` with their chords, and `Show in Traffic` when the source row still exists. The pivot row reads `→ Send its request to Recast`. The Evidence-row footer shows the Recast hint.
- Acceptance: evidence viewer, `Alt+M`: a row `Send to Recast  Ctrl+R` is present and enabled; `Enter` on it gives `✓ Sent to Recast #1`. Space on a finding with exchange evidence: `recast` is not `not here`.
- Bucket: fix now (rows for existing actions; no new chord)
- Files: `tools/findings/mod.rs`, `hexe-core/src/graph/derive.rs:1433` (label)
- Verified by: live run + code

### FINDINGS-04  A finding from a scan issue loses the check's description, remediation, severity and tags
- Severity: major
- Screen: findings   Sizes: all
- Evidence: live, F-1 from a `low 90% Reflected input: unencoded syn…` issue:
  ```
  │ Severity     None [Info] Low  Medium  High  Critical
  │ Tags        none
  │ Description empty · Enter writes it
  │ Remediation empty · Enter writes it
  ```
  and the export: `### Description` / `_Not written._`. Core has `Issue::to_finding_draft` (`hexe-core/src/scanner/outcome.rs:104-123`: title, severity, tags, description + `To verify:`, remediation, origin); it is called only from tests. The UI path builds `FindingSource::new(...)` and sets only `src.title` (`tools/scanner/mod.rs:1031-1038`); the view it reads from, `ScanIssueView`, carries `verify` but not description, remediation or tags (`engine/scanner.rs:992-1011`). `FindingSource` already has a `prefill` slot used for TLS job findings (`tools/findings/source.rs:66-70`).
- Skill: State and Async Work (do not drop data silently); owner decision 2 (no copy-paste between linked things).
- Change: `Alt+F` on a scan issue gives a finding with the issue's severity, tags, and the check's description and remediation already filled.
- Acceptance: as FINDINGS-01 up to `Ctrl+G` `f`: the row reads `F-1  Low …`, Description and Remediation are not `empty · Enter writes it`.
- Bucket: fix now
- Files: `engine/scanner.rs`, `tools/scanner/mod.rs`
- Verified by: live run + code

### FINDINGS-05  At 80x24 the selected status or severity can be cut out of its row
- Severity: major
- Screen: findings   Sizes: 80x24 (Status `Retest` also at 120x40)
- Evidence: `findings/80x24__chips-selected-value-cut.txt`, severity set to Critical:
  ```
  │ Status      [Draft] Confirmed
  │ Severity     None  Info  Low  Medium
  ```
  No bracket and no `…`: the row shows four unselected values. At 120x40 the Status row never shows `Retest` (`findings/120x40__chips-selected-value-cut.txt`: `[Draft] Confirmed  False positive  Fixed`); it appears only at 200 columns. `chip_run` stops at the row end (`tools/findings/render.rs:989-1021`).
- Skill: Responsive Behavior ("Keep the selected item visible"); Visual Hierarchy (do not hide an important value).
- Change: the row always shows the current value in brackets; values that do not fit are folded behind `…` or `+N`, or the row scrolls so the selected chip is in view.
- Acceptance: 80x24, Severity row, `→` five times: the row contains `[Critical]`. 120x40, Status = Retest: the row contains `[Retest]`.
- Bucket: fix now
- Files: `tools/findings/render.rs`
- Verified by: live run + capture

### FINDINGS-06  Menu titles and the Space menu name a finding by its raw UUID
- Severity: minor
- Screen: findings-menu   Sizes: all
- Evidence: `findings-menu/120x40__list-menu.txt`: `┏ Pivot · finding 01a20b21-a76b-7ed0-b84c-e0 ▴ 1 above ┓`; Space menu (live): `Act on finding 01a20bd…`. `app.rs:427` `NodeId::Finding(f) => format!("finding {f}")`, reused by `shell/app_quick.rs:432`. In the right-click variant the pivot block also scrolls its own first header off (`▴ 1 above`) in a 16-row menu on a 40-row screen. The title is the same in the evidence viewer, where the menu's other rows act on the evidence, not the finding.
- Skill: Visual Hierarchy and Accessibility (meaningful labels); CONV-20 (local fix).
- Change: the title reads `Pivot · F-2` (or `F-2 · evidence 1` in the viewer); the Space column reads `Act on F-2`; the menu opens with nothing scrolled away when it fits.
- Acceptance: Findings list, `.` → first line contains `F-2` and no UUID; right-click a row at 120x40 → no `▴ 1 above`.
- Bucket: fix now
- Files: `app.rs` (`pivot_node_title` needs the seq; `ToolView` can supply a label), `shell/app_quick.rs`, `tools/findings/mod.rs`
- Verified by: live run + capture

### FINDINGS-07  `→ open the finding` is offered inside Findings, where it does nothing
- Severity: minor
- Screen: findings-menu   Sizes: all
- Evidence: `findings-menu/120x40__pivot-scan-issue-finding.txt` then `Enter`: screen unchanged, no toast. From Detail or the viewer it moves focus back to the list (`mod.rs:1444-1448`), which loses the place. `derive.rs:1424-1428` always emits the row; `ToolView::adjust_pivots` (`tools/mod.rs:1676`) exists for a tool to drop or change pivots and Findings does not use it.
- Skill: fix-now class "an action the screen offers that does nothing"; CONV-05.
- Change: the row is not shown when the menu is opened on that finding inside Findings.
- Acceptance: Findings list, `.` → no `→ open the finding` row.
- Bucket: fix now
- Files: `tools/findings/mod.rs` (`adjust_pivots`)
- Verified by: live run + code

### FINDINGS-08  The inline field does not scroll: text past the row is typed blind, and a long title can be read nowhere
- Severity: minor
- Screen: findings   Sizes: all (worst at 80x24: about 26 cells)
- Evidence: `findings/120x40__title-field-long-typing.txt`: `│ Title       GET /api/v1/export abcdefghij klmnopqrst uvwx…` while the caret is 50 characters further right; typing `ZZ` changes nothing on screen (live; the export shows `… YZ ENDZZ`). `tools/findings/render.rs:676-693` pads the text from its start and clamps the cursor to the last cell. After saving, Detail and list both cut the title (`…`), and the viewer only shows Description/Risk/Remediation/Evidence.
- Skill: Input, Focus, and Editing › Text fields; Responsive Behavior (keep the selected item visible).
- Change: while editing, the field scrolls so the caret is visible (`‹` at the left when text is hidden). When the Title row is selected and cut, the viewer (or a wrapped second line) shows the whole title.
- Acceptance: Title, `Enter`, type 80 characters: the last typed character is on screen next to the cursor.
- Bucket: fix now
- Files: `tools/findings/render.rs`
- Verified by: live run + code

### FINDINGS-09  `Tab` while editing a field drops the typed text without a word
- Severity: minor
- Screen: findings   Sizes: all
- Evidence: live: Title, `Enter`, type `q?j` (`Title  GET /api/v1/exportq?j`), `Tab` → focus is on the viewer and the title is `GET /api/v1/export` again; no toast. `leave_pane`: `Some(Input::Field(..)) => self.input = None` (`mod.rs:2597-2603`); a click on another pane does the same (`:2625`). The filter field, by contrast, keeps its text on the same key.
- Skill: Input, Focus, and Editing › Text fields (keep editing state when switching panels).
- Change: leaving an open field with `Tab` or a click saves it (as the viewer text already is on leaving), or stays in the field. Only `Esc` discards.
- Acceptance: Title, `Enter`, type `X`, `Tab`, `Shift+Tab` → the title ends in `X`.
- Bucket: fix now
- Files: `tools/findings/mod.rs`
- Verified by: live run + code

### FINDINGS-10  `Enter` on `CVSS 4.0 not set` replaces the chosen severity with None and saves at once
- Severity: minor
- Screen: findings   Sizes: all
- Evidence: live: Severity `[Low]`, CVSS row, `Enter` → `Severity    follows CVSS (None)`, list row `F-1  None … 0.0`, version v1→v3 (`findings/120x40__cvss-open-metric-row.txt`). `Del` on any metric row then clears the whole vector with no confirm and leaves `[None]`, not Low. `mod.rs:1380-1390` writes the all-zero vector on the first `Enter`.
- Skill: Input, Focus, and Editing › Destructive action (consequence shown; proportional to reversibility).
- Options: (a) `Enter` opens the metric rows on a draft vector and nothing is saved until one metric is changed; clearing restores the severity that was set before; (b) keep, but the row says `Enter sets one · severity will follow it`; (c) leave.
- Recommendation: (a).
- Acceptance (a): Severity Low, CVSS `Enter`, `Enter` → severity is still `[Low]` and the title still says `v1`.
- Bucket: needs owner decision (changes how the CVSS row saves)
- Files: `tools/findings/mod.rs`, `tools/findings/detail.rs`
- Verified by: live run

### FINDINGS-11  Sort, the filter chips and Import/Export have no key and only partly a menu
- Severity: minor
- Screen: findings, findings-menu   Sizes: all
- Evidence: `keymap.md` §[findings]/[finding_list]: 33 unbound actions; `findings.sort.*` (7), `findings.filter.*` (11), `findings.export`, `findings.import`. On screen: sort by a column = click the header, or right-click the header for `Sort by …` (`mod.rs:2968-2981`; the header menu opens only for a pointer target, `:3450-3457`); filter chips = click only (`render.rs:447-459`); Export = list and detail menus; Import = list menu only. With the keyboard, all of these need the palette; the Space menu on a finding has none of them (live). Only `Shift+S` (reverse) and `x` (clear) are bound.
- Skill: Input, Focus, and Editing › Mouse support ("Match keyboard actions"); CONV-22.
- Change: the list's context menu (`Alt+M`) gains `Sort by ▸` and `Filter ▸` (severity and status with `✓`), next to the existing `Set status ▸`; no new chord.
- Acceptance: Findings list, `Alt+M`: rows `Sort by ▸` and `Filter ▸` exist; `Filter ▸ High` sets the `high` chip.
- Bucket: fix now (menu rows). Default chords for sort/filter stay with the owner.
- Files: `tools/findings/mod.rs`
- Verified by: live run + code

### FINDINGS-12  Export/Import dialog: field movement keys are not shown, the status row loses the title, the result path is cut
- Severity: minor
- Screen: dlg-findings-transfer   Sizes: all
- Evidence: `dlg-findings-transfer/80x24__export.txt`: key line `Enter exports · Space toggles · ←→ change · Esc cancels`, status row `1/2 │ Intercept off │ ◆ example`. `↑/↓` and `Tab` move between fields (`tools/findings/transfer.rs:371-387`, hard-coded) and are named nowhere. The focused field is marked by a bold accent label only (`dlg-findings-transfer/120x40__export-focus-status-row.ansi`). After export the only record of where the file went is the toast `✓ Exported 2 findings · …indings.md · redacted` (live).
- Skill: Input, Focus, and Editing (short footer for available actions; durable results); CONV-24 (local fix), CONV-04.
- Change: the key line starts with `↑↓ field`; the status row reads `Findings › Export findings`; the focused field also has the `▸` cursor; the toast keeps the file name whole (`hexe-findings.md`) and cuts the folder.
- Acceptance: open Export: key line contains `↑↓`; last row starts `Findings › Export findings`; after `Enter` the toast contains `hexe-findings.md`.
- Bucket: fix now
- Files: `tools/findings/transfer.rs`, `tools/findings/mod.rs` (`focused_title` is already right; the status row ignores it for this dialog)
- Verified by: live run + capture

### FINDINGS-13  The list footer offers `. pivot`, `n new`, `s status` when the filter matches nothing, and never shows `x clear`
- Severity: polish
- Screen: findings   Sizes: 120x40 (80x24 keeps `. pivot`)
- Evidence: `findings/120x40__filter-no-match.txt` last row: `0/0 │ … / filter · ^G go to · F8 mode · . pivot · n new · s status · ^P palette · Space menu` under `No matching findings / x clears the filters`. `hints()` picks `LIST_HINTS` whenever a filter is active (`mod.rs:3413-3414`); `x` is in no hint list.
- Skill: Input, Focus, and Editing ("footer for currently available actions"); CONV-17.
- Change: with a filter active the footer shows `x clear`; with no row it drops `. pivot` and `s status`.
- Acceptance: click a severity chip that matches nothing: footer contains `x clear` and not `s status`.
- Bucket: fix now
- Files: `tools/findings/mod.rs`
- Verified by: live run + capture

### FINDINGS-14  Two ways to mark "on": brackets in Detail and the export form, background only in the filter bar
- Severity: polish
- Screen: findings   Sizes: all
- Evidence: `findings/120x40__filter-chip-low-on.ansi` row 4 (the click landed on `med`; the file name says low): `^[[1m^[[48;2;51;65;90mmed` (bold on the selection background, no shape); the `.txt` of the same frame cannot tell which chip is on. Detail: `[Info]`; export form: `[draft] [conf]  fp`. `render.rs:447-453` uses `theme.active_subtab()`.
- Skill: Visual Hierarchy and Accessibility ("Pair status colors with text or shape"); CONV-16.
- Options: (a) filter chips that are on get brackets like the other two places; (b) leave (NO_COLOR falls back to bold underline, so it is not colour-only there).
- Recommendation: (a) if the row has room at 80 columns (it has 10 spare cells).
- Bucket: needs owner decision (look of the chip rows)
- Files: `tools/findings/render.rs`
- Verified by: capture

### FINDINGS-15  The empty state leads with the mouse and ends with a hint that cannot apply
- Severity: polish
- Screen: findings   Sizes: all
- Evidence: `findings/120x40__empty.txt`:
  ```
  No findings yet
  Right-click a request in any tool
  › Create finding (Alt+F)
  n starts a blank one
  Select one · . pivots
  ```
  (`mod.rs:110-118`). The last line asks to select a row in an empty list; "in any tool" uses the classic word.
- Skill: empty states say what to press next; CONV-10 (local fix).
- Change: `No findings yet` / `Alt+F on a request or scan issue makes one` / `n starts a blank one`.
- Acceptance: empty Findings: no line mentions right-click first or `. pivots`.
- Bucket: fix now
- Files: `tools/findings/mod.rs`
- Verified by: live run + capture

---

## Pivot path, counted (live, 120x40)

| From | To a request ready in Recast | Steps |
|---|---|---|
| Finding made from a Traffic row, list | `.` `Enter` then `Alt+Shift+R` | 3 keys, works; the row label does not name Recast |
| Finding made from a scan issue, list | none | not possible (FINDINGS-01) |
| Any finding, Evidence row or evidence viewer | none (`Ctrl+R` → `Nothing to send`) | select all + copy + new Recast tab + paste + set target by hand |
| Finding → its row in Traffic | none | no "show in Traffic" anywhere |
| Finding → host in Map | none from the pivot menu (the neighbour edge exists in `derive.rs:722-728`, no pivot is built from it) | — |

## Where this contradicts earlier notes

- `journeys.md` J2 says the finding pivot has one row and there is no path. That is true for the scan-issue finding it used; a Traffic-row finding has the second row and it works.
- J2 and my prompt say the viewer's context menu is clipped at the right edge. Not reproduced at 80x24 or 120x40, keyboard-opened with the caret at line end or right-clicked in the last columns: the menu shifts left and is whole (`findings-menu/80x24__viewer-menu-caret-at-end.txt`).
- capG: "`s` pressed with the list focused: no menu visible". The menu opens (`findings-menu/120x40__status-menu-list-live.txt`). CONV-17's entry for `s` on the Findings list should be dropped.
- capG: "the pasted text appended rather than replacing the old title". That is normal field behaviour (the field opens with the current title and the caret at the end).

## Noticed, left alone

- Group 12: `Ctrl+R` and the `Send to Recast` menu row on a scan issue also say `Nothing to send` (J2); `ScanIssueView` is the shared cause of FINDINGS-04.
- Shell: the Space menu on a finding offers `make a finding` as available, and Go shows `Jobs 0` while two scan tasks exist (live).
- Shell: Recast's first-visit Tour box covers the request that the pivot just sent (seen live after `Alt+Shift+R`; CONV-18).
- Insertion mode: the legend does not name the parameter (`2/9 param.value`, `4/9 param.value`); I scanned `page` instead of `q` once because of it.
- GLOBAL-05 applies to `✓ Exported …` and `✓ Created F-1` toasts (no record afterwards).
- Detail rows mark the selected row with the selection background only (no `▸`), unlike the list (`findings/120x40__focus-detail-evidence-row.ansi` row 14); consistent with Settings fields, so not filed.

## Could not verify

- The menu clipping reported by the coordinator (see above); it may need a width under 80 or the stacked deck.
- The stacked deck below 80 columns, `Ctrl+Shift+.`/`,` and `Ctrl+Shift+B` (kitty chords under tmux).
- Import (no second project to import into; the form was only opened), `Replace <file>?`, `Remove this evidence?`, merge and duplicate menus (no duplicate pair was produced).
- Whether the terminal cursor is the only mark of an open inline field (tmux captures do not show the cursor cell).
- NO_COLOR and 16-colour rendering of the Findings chips (read from the theme rules in `conventions.md` §1.2, not captured).
- Hostile `/long`, `/binary`, `/badutf` evidence (capG's hostile captures cover `/ansi` and `/wide` only).

## Extra captures taken

- `findings/120x40__empty`, `findings/80x24__empty`
- `findings/120x40__filter-no-match`, `findings/80x24__filter-no-match`, `findings/120x40__filter-chip-low-on`
- `findings/120x40__cvss-open-metric-row`
- `findings/120x40__title-field-long-typing`
- `findings/120x40__chips-selected-value-cut`, `findings/80x24__chips-selected-value-cut`
- `findings-menu/120x40__pivot-scan-issue-finding`, `findings-menu/120x40__after-pivot-request-behind`
- `findings-menu/120x40__viewer-menu`, `findings-menu/80x24__viewer-menu-caret-at-end`
- `findings-menu/120x40__status-menu-list-live`
- `dlg-findings-transfer/120x40__export-focus-status-row`
