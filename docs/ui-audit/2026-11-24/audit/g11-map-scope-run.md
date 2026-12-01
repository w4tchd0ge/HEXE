# Group 11 · Map: scope, credentials, running tools

Screens: `map-scope`, `dlg-scope-rule`, `dlg-scope-confirm`, `dlg-path-prompt`, `map-creds`, `dlg-cred-form`, `menu-run`, `dlg-run-confirm`,
`dlg-run-blocked`, `dlg-edit-command`, `dlg-nmap-scan`, `dlg-import-followup`, `dlg-batch`. Binary `hexe-before`. Paths are relative to
`crates/hexe-tui/src/` unless they start with `captures/`. Live checks ran in `a11-t` (`--temp`, proxy 23501, hostile origin 23502, stand-in
`nmap/ffuf/nxc/sslscan` scripts on PATH). No tool was run: every run confirm was cancelled.

## Summary

1. The gating dialogs are in good shape where it matters most: the out-of-scope confirm defaults to Cancel, has no accelerator, names the target,
   the reason and the exact argv; the review dialog scrolls at 80x20 and fails closed below a usable size. No blocker.
2. The weak spot is the **nmap path**: its command review is a different, thinner dialog than every other run confirm, wraps the command inside
   an argument, does not say "out of scope" in the title, and `Esc` there throws away the scan form as well.
3. Several dialogs do not show the **exact target**: `Only 127.0.0.1 +1 will be in scope`, the nmap form's `From scope · 1 include rule` under a
   hand-typed target, the batch title `Run on 5 shown` over two visible rows.
4. Two reported oddities are **not reproducible or are by design**: `Esc` in Edit command returns to the confirm (one layer); the scope form's
   Protocol keys are shown when that field is focused. The stale path error and the clipped title are real.
5. 23 findings: 0 blocker, 4 major, 13 minor, 6 polish; 19 fix now, 4 owner decision.

## Works well, leave alone

- Out-of-scope run confirm: Cancel filled, `Run anyway` in `danger`, `Y` does nothing, `Enter` cancels (checked live), body says who/what is
  logged, the argv is printed with `$` and placeholders explained (`hexe-job-XXXXXX: the job's private folder`).
- Review dialog responsiveness: at 80x24 the optional note lines give way, at 80x20 and 60x16 the body scrolls with the key line and buttons
  pinned, at 70x12 `Terminal too small to review this command · Enlarge the window to see it · Esc cancels` with only `[ Cancel ]`
  (`captures/before/dlg-run-confirm/{80x20,60x16,70x12}__a11-out-of-scope-ffuf-small.txt`).
- `Edited command (kept for this project) · E edits or resets it` appears in the confirm after an edit; the denylist refusal is one plain sentence
  in the form (`-iL reads its targets from a file: not allowed in an edited command`).
- Secret field: every typed character (space, `?` included) is masked as `•`; a pasted two-line value is refused with `password may not contain
  line breaks · not pasted`; the edit form shows a fixed-length mask for a stored secret; hint `goes to the OS keychain only, never copied`.
- Printable keys are safe in every form tried (`a b?q`, Space, `j` typed into Port, Target, argv fields; nothing fired).
- Credential and scope forms show a per-field hint line, including `←/→ or Space` for the Kind and Protocol selectors when they are focused.
- `Remove scope rule?` and `Delete credential?` follow the destructive recipe exactly (target line, consequence, `Del or Y … · Esc keeps it`).
- Blocked-run dialogs offer the next step as the default button (`Copy command`, `Choose file…`, `Add credential…` with the host prefilled).
- Run menu rows carry the reason in the right column (`not installed`, `no wordlist`, `needs a password`), and the Map card's Next rows say
  `asks first · not in scope` before anything is opened.
- The origins checklist prints all its keys (`Space toggles · A all · Enter adds 2 · Esc skips all`) and the button counts follow the ticks.
- Wordlist menu over the confirm: `Esc` returns to the confirm, one layer.

## Findings

### RUN-01  The nmap command review is a different dialog from every other run confirm
- Severity: major
- Screen: dlg-run-confirm (nmap review)   Sizes: all
- Evidence: `captures/before/dlg-run-confirm/120x40__a11-nmap-review-out-of-scope-target.txt`:
  ```
  ┏ Run nmap: All TCP ports? ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
  ┃  /home/user/.cache/hexe-ui-audit/a11-files/bin/nmap -  ┃
  ┃  p- -sV -T4 -oX - 127.0.0.1 10.0.0.9                   ┃
  ┃  Not in scope: 10.0.0.9 · runs only if you confirm     ┃
  ┃  (recorded)                                            ┃
  ┃          Tab then Enter runs it · Esc cancels          ┃
  ```
  against the action confirm `captures/before/dlg-run-confirm/120x40__out-of-scope.txt` (`Out of scope · run …`, `Active action on
  127.0.0.1:22/tcp.`, `This exact command runs:`, `$ …`, `[ Edit command… ]`). The nmap one has no `Out of scope` title, no target line, no `$`
  block, and the argv is wrapped as prose so `-p-` is split into `-` / `p-`. Built in `tools/target/mod.rs:3209` and `tools/target/scan.rs`;
  the action confirm in `tools/target/run.rs:1815-1900`.
- Skill: Input, Focus, and Editing › Destructive action (exact target and consequence); Visual Hierarchy (stable labels).
- Change: a scan started from `Scan with nmap` is reviewed in the same dialog as any other run: the title says `Out of scope · run nmap: …?`
  when a target is outside scope, the body names the targets, and the command is in the `$` block where a line only breaks between arguments.
- Acceptance: `n`, add ` 10.0.0.9` to Target, `Enter`: title starts `Out of scope`; no line of the command ends in a lone `-`; the key line is
  the same sentence as in `dlg-run-confirm/*out-of-scope`.
- Bucket: fix now
- Files: `tools/target/mod.rs`, `tools/target/scan.rs`, `tools/target/run.rs`
- Verified by: live run

### RUN-02  `Esc` in the nmap command review also discards the scan form
- Severity: major
- Screen: dlg-nmap-scan → dlg-run-confirm   Sizes: all
- Evidence: live: `n`, type ` 10.0.0.9`, `Tab`, `Down`, `Enter` (review opens), `Esc` → no dialog left, status row back to
  `23502 http │ Intercept off   Enter open · …`; the typed target and the chosen profile are gone. `Esc` in Edit command, by contrast, returns
  to the confirm under it (checked live). `tools/target/mod.rs:3209` (the review replaces the form instead of stacking on it).
- Skill: Input, Focus, and Editing › Modal dialog (restore the prior valid focus target); CONV-06.
- Change: `Esc` (or `[ Cancel ]`) on the nmap review goes back to `Scan with nmap` with the target text and profile as they were; a second
  `Esc` closes the form.
- Acceptance: the key sequence above ends with `┏ Scan with nmap` on screen and `Target › 127.0.0.1 10.0.0.9`.
- Bucket: fix now
- Files: `tools/target/mod.rs`, `tools/target/scan.rs`
- Verified by: live run

### SCOPE-01  `Start the target scope?` does not name everything it puts in scope
- Severity: major
- Screen: dlg-scope-confirm   Sizes: all
- Evidence: `captures/before/dlg-scope-confirm/120x40__start-scope-with-name.txt`:
  ```
  ┃           Only 127.0.0.1 +1 will be in scope           ┃
  ┃    Intercept and the scope filters follow it at once   ┃
  ┃           Tools may run there without asking           ┃
  ┃            Enter or Y adds it · Esc cancels            ┃
  ```
  `tools/target/mod.rs:1570` (`columns::fit(what, 36)`). The `+1` is `localhost`, which the previous dialog asked about; here it is a number.
  This is the dialog after which tools stop asking.
- Skill: Input, Focus, and Editing › Destructive action ("Show the exact target and consequence").
- Change: every rule being added is named, one per line if needed (`Only 127.0.0.1 and localhost will be in scope`).
- Acceptance: host with a PTR name, `a`, `Enter` (Add both): the second dialog shows both `127.0.0.1` and `localhost` and no `+1`.
- Bucket: fix now
- Files: `tools/target/mod.rs`
- Verified by: live run

### RUN-03  Out-of-scope confirm: title cut by the border with no mark and no `?`
- Severity: major
- Screen: dlg-run-confirm   Sizes: all (the box is 58 cells at every size)
- Evidence: `captures/before/dlg-run-confirm/120x40__out-of-scope.txt`, same at 80x24 and 200x60:
  ```
  ┏ Out of scope · run nmap: SSH algorithms, host key, auth┓
  ```
  The status row has the full text (`… auth methods? │`), and at 80x24 it has no title at all (`Map │ Intercept off`). `tools/target/run.rs:1828`
  builds the title; the box width is fixed (`run.rs:1366`, `DIALOG_ROW = 56`). The cut removes the end of the action's name on the one dialog
  that asks to override scope.
- Skill: Responsive Behavior (clipping); CONV-04.
- Change: the title ends in `…?` when it does not fit, or the dialog grows with the title up to the screen width; the full action label is
  always in the body (first line: `nmap: SSH algorithms, host key, auth methods on 127.0.0.1:22/tcp`).
- Acceptance: service 22, `r`, Run, `Enter` at 80x24: the top border reads `… ━┓` or `…?┓` with a visible `…`, never a word cut at `┓`; the
  full label is readable in the box.
- Bucket: fix now
- Files: `dialog.rs`, `ui/overlay.rs`, `tools/target/run.rs`
- Verified by: live run

### RUN-04  Cancel-default run confirms: three wordings, none says what `Enter` does
- Severity: minor
- Screen: dlg-run-confirm   Sizes: all
- Evidence: `Tab to Run anyway, then Enter · E edits · Esc cancels` (`120x40__out-of-scope.txt`, `run.rs:1846`); `Tab, then Enter runs anyway ·
  E edits · L records live` (`120x40__a11-out-of-scope-ffuf-name.txt`, `run.rs:1553`, `Esc cancels` dropped to fit); `Tab then Enter runs it ·
  Esc cancels` (nmap review). `Enter` alone closes the dialog without running and without a word (checked live). The test
  `scope_override_dialog_defaults_to_cancel` (`run.rs:2363-2371`) asserts that `Y` must not confirm, so the CONV-02 ruling ("offer `Y`") does
  not fit this dialog as written.
- Skill: Input, Focus, and Editing › Destructive action; CONV-02.
- Change: one sentence for all three; it names what `Enter` does now.
- Acceptance: all three states show the same key line; pressing only the keys it names gives the result it names.
- Bucket: needs owner decision. Options: (a) keep the deliberate two-step, one wording: `Enter keeps · Tab, Enter runs anyway · Esc cancels`;
  (b) follow CONV-02 and let `Y` run (weakens the override guard); (c) type the host name to override. Recommend (a).
- Files: `tools/target/run.rs`, `tools/target/mod.rs`
- Verified by: live run

### RUN-05  Run confirm: keys that work are missing from the key line, and `Esc cancels` is the first part dropped
- Severity: minor
- Screen: dlg-run-confirm   Sizes: all
- Evidence: `captures/before/dlg-run-confirm/120x40__in-scope-ffuf.txt`:
  ```
  ┃  Wordlist: common · W picks another                    ┃
  ┃  [ ] Record hits live through a private recorder · L   ┃
  ┃  [ ] Don't ask again for this action in this project   ┃
  ┃   Enter runs · E edits · L records live · Space ticks  ┃
  ```
  No `Esc cancels`; `L` is named twice; `Space ticks` does not say which of the two boxes (it ticks `Don't ask again`; in the out-of-scope
  variant there is no such box and Space does nothing, checked live). `run.rs:1539-1585` drops `Esc cancels` first.
- Skill: Input, Focus, and Editing (short footer for currently available actions).
- Change: the key line always ends with `Esc cancels`; a key already printed on its own row (`· L`, `W picks another`) is not repeated; the
  `Don't ask again` row carries its key the way the recorder row does.
- Acceptance: in-scope ffuf confirm: key line `Enter runs · E edits · Esc cancels`; the checkbox row ends `· Space`.
- Bucket: fix now
- Files: `tools/target/run.rs`
- Verified by: capture, live run (out-of-scope variant)

### RUN-06  Scrolled review: no hint that the body scrolls, and a toggle row can be off screen
- Severity: minor
- Screen: dlg-run-confirm   Sizes: under 23 rows (80x20, 60x16); at 80x24 the unedited ffuf override is exactly full height
- Evidence: `captures/before/dlg-run-confirm/80x20__a11-out-of-scope-ffuf-small.txt`:
  ```
  ┃  it starts                                             ┃
  ┃                                                       ▼┃
  ┃ Tab, then Enter runs anyway · E edits · L records live ┃
  ┃[ Run anyway ]   [ Edit… ]   [ Wordlist… ]   [ Cancel ] ┃
  ```
  The `[ ] Record hits live…` row is below the fold; the only cue is `▼`. Nothing names `↑↓`/PgDn (`dialog.rs:760-790` handles them).
  `ui/overlay.rs:558-570`.
- Skill: Responsive Behavior; Input, Focus, and Editing (footer); CONV-14.
- Change: when the body scrolls the cue reads `↓ N more` and the key line (or the border) says `↑↓ scroll`.
- Acceptance: at 80x20 the box shows `↓ 3 more` (or the real count) and `↑↓ scroll`; `Down` three times shows the recorder row.
- Bucket: fix now
- Files: `ui/overlay.rs`, `tools/target/run.rs`
- Verified by: live run

### RUN-07  The review dialog covers the status row at 80x24, and its buttons touch the border
- Severity: minor
- Screen: dlg-run-confirm, dlg-batch   Sizes: 80x24 (and smaller)
- Evidence: `captures/before/dlg-run-confirm/80x24__a11-out-of-scope-ffuf-name.txt` row 24:
  ```
   Map › Out ┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛porary
  ```
  and `captures/before/dlg-batch/80x24__confirm-run-on-n.txt` row 1 (the top border over the context line). Buttons:
  `┃[ Run ]   [ Edit command… ]   [ Wordlist… ]   [ Cancel ]┃` (`dlg-run-confirm/*in-scope-ffuf.txt`, all sizes).
- Skill: Responsive Behavior (clipping at the test size).
- Change: the dialog keeps the context line and the status row free (it scrolls one row earlier); the button row keeps one cell of padding
  (shorter labels at 58 cells, as `[ Edit… ]` already does in the override variant).
- Acceptance: at 80x24 rows 1 and 24 show no `┏`/`┗`; there is a space between `┃` and `[`.
- Bucket: fix now
- Files: `ui/overlay.rs`, `tools/target/run.rs`
- Verified by: live run

### RUN-08  Edit command: the focused argument is marked only by the terminal caret
- Severity: minor
- Screen: dlg-edit-command   Sizes: all
- Evidence: `captures/before/dlg-edit-command/120x40__nmap.ansi` and live: every argument cell is `ESC[4m` on `48;2;22;24;29`, every row
  number is muted, whichever one has focus; only `tmux #{cursor_y}` moved with `Down`. The scope form marks the focused field's label in bold
  accent (`dlg-scope-rule/120x40__a11-edit-host-focused.ansi`: `ESC[1m ESC[38;2;255;140;66m Port`), and the Reset row is filled when focused
  (`dlg-edit-command/120x40__a11-reset-row-focused.ansi`). Renderer `tools/target/render.rs:1929`. Also: first focus is argument 1, `Program`
  is not reachable and nothing says it is fixed.
- Skill: Visual Hierarchy and Accessibility (focus indicators that survive monochrome); conventions §1.2.
- Change: the focused argument's number (or a `▸`) is bold accent like the other forms' labels; `Program` reads as fixed (muted, `· fixed`).
- Acceptance: `e` in a confirm, `Down` twice: row `3` is the only one with a bold accent number.
- Bucket: fix now
- Files: `tools/target/render.rs`, `tools/target/args.rs`
- Verified by: live run

### RUN-09  `Scan with nmap`: `From scope · N include rules` stays under a hand-typed target
- Severity: minor
- Screen: dlg-nmap-scan   Sizes: all
- Evidence: live, after typing ` 10.0.0.9` into the field:
  ```
  ┃  Target › 127.0.0.1 10.0.0.9                              ┃
  ┃           From scope · 1 include rule                     ┃
  ```
  `tools/target/scan.rs:156-171` (`source_line` reads only `from_scope`, never the field).
- Skill: Input, Focus, and Editing › Destructive action (exact target); State and Async Work (stale state).
- Change: once the text differs from the scope-derived list the line says so (`Edited · 10.0.0.9 is not in scope`).
- Acceptance: the keys above: the line under Target no longer says `From scope` and names `10.0.0.9`.
- Bucket: fix now
- Files: `tools/target/scan.rs`
- Verified by: live run

### RUN-10  Batch: title count and filter disagree with the list behind it; long target lists fold to `+N more`
- Severity: minor
- Screen: dlg-batch   Sizes: all
- Evidence: `captures/before/dlg-batch/120x40__pick-menu.txt`: context line `/ http  clear  1 host`, two service rows visible (443, 21502),
  menu title `┏ Run on 5 shown ━`, with no `· filter http` although `batch.rs:782-790` adds it for a filter. Rows then say `· 2 services`,
  `· 1 service`. The confirm lists targets (`Targets: localhost:443/tcp, localhost:21502/tcp`) but folds them past a cap
  (`batch.rs:827-831`, `+2 more`; code only).
- Skill: Input, Focus, and Editing › Destructive action; app-patterns "Batch operations with a reviewed target set".
- Change: the title counts what the user sees and names the Map filter in force; the confirm's target list scrolls instead of folding.
- Acceptance: filter `http`, palette `Run action on matching services`: title `Run on 2 shown · filter http`.
- Bucket: fix now
- Files: `tools/target/batch.rs`
- Verified by: capture (count), code only (fold)

### SCOPE-02  Path prompt keeps an error about a path that is no longer in the field
- Severity: minor
- Screen: dlg-path-prompt   Sizes: all
- Evidence: `captures/before/dlg-path-prompt/120x40__tab-completed-stale-error.txt`:
  ```
  ┃  File  /home/user/.cache/hexe-ui-audit/capF-files/scan.xml          ┃
  ┃  No such file · /nonexistent/x.xml                                  ┃
  ```
  Reproduced live (also after one typed character). By design the line is only muted (`tools/target/scope.rs:501-503`, `stale`). The dialog also
  jumps from 64 to 100 columns when the error appears (`120x40__import-scan.txt` vs `120x40__error-no-file.txt`).
- Skill: State and Async Work (stale result shown as current); CONV-24.
- Change: editing or completing the path brings the help line back; the box keeps one width.
- Acceptance: `i`, `/nonexistent/x.xml`, `Enter`, `Ctrl+U`, type a valid prefix, `Tab`: no `No such file` on screen; box width unchanged.
- Bucket: fix now
- Files: `tools/target/scope.rs`, `tools/target/render.rs`
- Verified by: live run

### SCOPE-03  `Also put localhost in scope?`: the body cannot be parsed, and two dialogs chain
- Severity: minor
- Screen: dlg-scope-confirm   Sizes: all
- Evidence: `captures/before/dlg-scope-confirm/80x24__also-put-name.txt`:
  ```
  ┃    From a PTR record · unverified · tools target it    ┃
  ┃      Address only: runs against the name ask first     ┃
  ┃     Enter adds both · O address only · Esc cancels     ┃
  ```
  then `Start the target scope?` follows (live: `a`, `Enter`). `tools/target/mod.rs:1695-1706`, `:1566`. `Esc` on the second cancels both
  (nothing added; checked).
- Skill: Input, Focus, and Editing › Destructive action (confirmation proportional).
- Change: one dialog when the scope is empty: it names the address and the name, says the scope starts, and offers `[ Add both ] [ Address
  only ] [ Cancel ]`. The second line becomes a sentence (`Address only: tools that target the name will ask first`).
- Acceptance: empty scope, host with a PTR name, `a`: one dialog; `Enter` ends with toast `✓ In scope · 127.0.0.1, localhost`.
- Bucket: needs owner decision. Options: (a) merge as above; (b) keep two dialogs, fix the sentence and SCOPE-01 only; (c) drop `Start the
  target scope?` when the name question was just answered. Recommend (a).
- Files: `tools/target/mod.rs`
- Verified by: live run

### SCOPE-04  Scope list at 80 columns: footer shows two of six actions; `Enter` (edit) is in no footer
- Severity: minor
- Screen: map-scope, map-creds   Sizes: 80x24 (Enter: all)
- Evidence: `captures/before/map-scope/80x24__two-rules.txt` last row: `Scope │ Intercept off   a include · e exclude · ^P palette · M-; menu`;
  120x40 adds `Space toggle · Del remove`, 200x60 `u undo`. `captures/before/map-creds/80x24__a11-data-footer.txt`: `a add · F2 edit · ^P
  palette · Space menu` (no `t test`, `Del delete`). `Enter` opens the edit form on both lists (checked live) and is shown at no width.
  Space toggles a rule here and opens the Space menu one view to the right (creds), which only the `M-;` hint signals.
- Skill: Input, Focus, and Editing (footer for currently available actions).
- Change: with a rule selected the 80-column footer leads with what acts on the row (`Space toggle · Enter edit · Del remove`), then `a
  include`; the creds footer shows `Enter edit`.
- Acceptance: 80x24, scope view with one rule: the last row contains `Space toggle` and `Enter edit`.
- Bucket: fix now
- Files: `tools/target/mod.rs` (hint ranks)
- Verified by: capture, live run

### SCOPE-05  Scope and credential dialogs: status row has no dialog title; import/export prompts hide Tab completion
- Severity: minor
- Screen: dlg-scope-rule, dlg-cred-form, dlg-path-prompt, dlg-edit-command, dlg-nmap-scan   Sizes: all
- Evidence: `dlg-scope-rule/80x24__edit.txt` last row `Scope │ Intercept off │ ◆ example`; `dlg-edit-command/80x24__nmap.txt` `22 ssh │
  Intercept off │ ◆ temporary`; `dlg-nmap-scan/80x24__with-scope-targets.txt` `445 microsoft-ds │ …`. Shared dialogs show `Map › Remove scope
  rule? │`. `dlg-path-prompt/120x40__import-scope.txt`: `Enter imports · Esc cancels` while `import-scan` says `Enter imports · Tab completes ·
  Esc cancels` (`tools/target/scope.rs:675-700`). Dialog title `Import scan…` keeps the menu's ellipsis.
- Skill: Input, Focus, and Editing (footer and context); CONV-24.
- Change: the status row reads `Map › Add include rule`, `Map › Edit command`, `Map › Scan with nmap`; every path prompt that completes says
  `Tab completes`; the title is `Import scan`.
- Acceptance: `a` in the scope view: last row starts `Map › Add include rule │`.
- Bucket: fix now
- Files: `tools/target/mod.rs`, `tools/target/scope.rs`
- Verified by: capture

### CREDS-01  Credential form hint is cut at every size
- Severity: minor
- Screen: dlg-cred-form   Sizes: all (the box is 64 cells)
- Evidence: `captures/before/dlg-cred-form/200x60__add.txt` and 120x40, 80x24:
  ```
  ┃ Required · shown as «cred:<label>» wherever the secret woul… ┃
  ```
  Renderer `tools/target/render.rs:1700`. The form also has no blank row under the title, unlike the scope form.
- Skill: Responsive Behavior (clipping); CONV-04.
- Change: the hint fits 60 cells or wraps to two lines (`Required · shown as «cred:<label>» in commands and logs`).
- Acceptance: `a` in creds at 80x24: no `…` in the hint line.
- Bucket: fix now
- Files: `tools/target/creds.rs`, `tools/target/render.rs`
- Verified by: capture

### RUN-11  Blocked-run and empty-state copy names places the lens does not have
- Severity: minor
- Screen: dlg-run-blocked, map-scope (empty)   Sizes: all
- Evidence: `captures/before/dlg-run-blocked/120x40__needs-credential.txt`: `needs a stored password credential · add one in / Target ›
  Credentials` (lower-case start; the view is `Map › creds`). `captures/before/map-scope/120x40__empty.txt`: `Or use Add to scope in Site map`.
  Toast copy `Select a service in Target › Services first` (`tools/target/run.rs:68`, `:536`). `dlg-run-blocked/*needs-wordlist.txt` ends a
  line with `Choose a file:` followed by an unrelated sentence (`run.rs:1195`).
- Skill: Visual Hierarchy and Accessibility (meaningful labels); CONV-10 (local part of CONV-11).
- Change: under the lens shell these read `Map › creds`, `Or press a on a host in the Map`; the credential sentence starts with a capital; the
  wordlist dialog ends with the config line, not `Choose a file:`.
- Acceptance: the two captures above contain no `Target ›` and no `Site map`.
- Bucket: fix now
- Files: `tools/target/run.rs`, `tools/target/mod.rs`
- Verified by: capture

### RUN-12  Import follow-ups put their keys in the status row with `⏎`, and without verbs at 80 columns
- Severity: polish
- Screen: dlg-import-followup   Sizes: all; verbs lost at 80x24
- Evidence: `captures/before/dlg-import-followup/120x40__add-origin-as-service.txt` last row `Map › ⏎ add · Esc skip`;
  `80x24__a11-origins-checklist.txt` last row `Map › Space · A · ⏎ · Esc`. `tools/target/origins.rs:21-25`.
- Skill: Input, Focus, and Editing (footer); CONV-01.
- Change: the status row shows `Map › <dialog title>` like other dialogs; the keys stay in the dialog's own key line (already there).
- Acceptance: no `⏎` in any capture of this screen.
- Bucket: fix now
- Files: `tools/target/origins.rs`, `tools/target/mod.rs`
- Verified by: live run

### RUN-13  Command block wraps with stray leading spaces
- Severity: polish
- Screen: dlg-run-confirm   Sizes: all
- Evidence: `captures/before/dlg-run-confirm/120x40__a11-out-of-scope-ffuf-name.txt`:
  ```
  ┃  $ /home/user/.cache/hexe-ui-audit/a11-files/bin/ffuf  ┃
  ┃     -u http://localhost:23502/FUZZ -w /home/user/      ┃
  ┃    .cache/hexe-ui-audit/a11-files/words.txt -ac -t 40  ┃
  ┃     -rate 100 -of json -o /tmp/hexe-job-XXXXXX/output  ┃
  ```
  Continuation lines are indented 4 or 5 cells depending on where the break fell; a path is broken at `/`. `ui/overlay.rs:577-600`.
- Skill: Visual Hierarchy (stable spacing).
- Change: continuation lines share one indent; the space that caused the break is dropped.
- Acceptance: every continuation line of the `$` block starts in the same column.
- Bucket: fix now
- Files: `ui/overlay.rs`
- Verified by: live run

### SCOPE-06  Scope header shows the absolute `scope.toml` path, cut at the right
- Severity: polish
- Screen: map-scope   Sizes: all
- Evidence: `captures/before/map-scope/80x24__data.txt`: `━ ▸ Scope · 1 include · 0 exclude ━ Saved to /home/user/.cache/hexe-ui-audit/… ━`;
  at 120x40 the file name is still cut (`…/20261124-010053-c6… ━`). `tools/target/render.rs:1353`.
- Skill: Responsive Behavior (content priorities).
- Change: the path is cut from the left so the file name survives (`Saved to …/c62aa431/scope.toml`), home shown as `~`; under about 100
  columns only `Saved`.
- Acceptance: 80x24 header ends in `scope.toml ━` or shows `Saved ━`.
- Bucket: fix now
- Files: `tools/target/render.rs`
- Verified by: capture

### CREDS-02  Form errors in lower case; disabled toolbar words differ between scope and creds
- Severity: polish
- Screen: dlg-cred-form, map-scope, map-creds   Sizes: all
- Evidence: `dlg-cred-form/120x40__error-label-empty.txt` `label is empty`; `120x40__a11-secret-typed-and-pasted.txt` `password may not contain
  line breaks · not pasted` (`hexe-core/src/creds/model.rs:361`, `tools/target/creds.rs:325`); scope errors are sentence case (`An include rule
  needs a host · * means any`). `map-scope/120x40__empty.ansi` row 3: `Edit`, `Remove` in `143;150;163` (muted); `map-creds/120x40__empty.ansi`
  row 4: `Edit`, `Test unlock`, `Delete` in `99;106;118` (disabled). Section titles `Include (2)`, `Exclude (0)` (CONV-12).
- Skill: Visual Hierarchy and Accessibility (semantic slots).
- Change: `Label is empty`, `Password may not contain line breaks · not pasted`; both toolbars use `text_disabled` for a word that cannot act;
  `Include · 2`.
- Acceptance: the captures above re-taken show a capital first letter and the same colour for disabled words.
- Bucket: fix now
- Files: `tools/target/creds.rs`, `tools/target/render.rs`
- Verified by: capture

### RUN-14  Form keys live outside the keymap and the help overlay
- Severity: polish
- Screen: dlg-scope-rule, dlg-cred-form, dlg-nmap-scan, dlg-edit-command, origins list   Sizes: all
- Evidence: `tools/target/scope.rs:426-444`, `creds.rs:305-395`, `scan.rs:190-237`, `args.rs:220-237`, `origins.rs:157-166` match raw
  `Key::…`; keymap.md §5 lists them as absent from help. Each form prints its keys in its own key line, with gaps: `Shift+Tab`/`↑↓` in the
  scope and credential forms, `Tab` in Edit command, `j/k`, `Home/End` in the origins list are shown nowhere.
- Skill: Input, Focus, and Editing (contextual help).
- Change: no rebinding; the help overlay gets a "Forms" group listing the fixed keys (Tab/Shift+Tab, ↑↓, ←/→ or Space on a selector, Enter,
  Esc), shown under "Here" while a form is open.
- Acceptance: `a` in scope, `F1`: a `Forms` group is listed first.
- Bucket: needs owner decision. Options: (a) help group as above; (b) route the forms through `Action`s in a `[form]` context so they are
  rebindable (larger); (c) leave. Recommend (a).
- Files: `help/`, the five form files
- Verified by: code only (key lines: capture)

### RUN-15  The wordlist menu replaces the confirm it belongs to
- Severity: polish
- Screen: dlg-run-confirm   Sizes: all
- Evidence: `captures/before/dlg-run-confirm/120x40__wordlist-menu-over-confirm.txt`: only an untitled two-row menu (`▸ ✓ common · /home/user/
  .cache/hexe-ui-audit/capF-fi… ┃`), the confirm is not drawn; paths cut at the right so two lists in one folder look alike. `Esc` brings the
  confirm back (checked).
- Skill: Input, Focus, and Editing › Modal dialog (context kept); CONV-20.
- Change: the menu has a title (`Wordlist for ffuf: common paths`) and cuts paths from the left.
- Acceptance: `w` in the ffuf confirm: the box has a title and each row ends in the file name.
- Bucket: needs owner decision (menu titles are an app-wide look: CONV-20). Options: (a) title + left cut; (b) draw the menu over the still
  visible confirm; (c) leave. Recommend (a).
- Files: `tools/target/run.rs`, `menu.rs`
- Verified by: capture, live run

## Checked and found in order (no finding)

- Layout fit: scope and creds are a list plus forms (edit structured data); run is selector → menu → reviewed confirm (operate resources with
  explicit action state). Roles are stable; the Map card stays visible behind dialogs at 120 and 200 columns.
- Focus return: after every dialog and menu closed, the same Map row or rule was selected.
- Hostile content: no server-controlled string reaches these dialogs except host names and labels, which pass `columns::clean`
  (`render.rs:1353`, `scan.rs:176`); no OSC in the `.ansi` files of this group.
- Mouse: toolbar words, buttons, checkboxes, argv fields and scan profiles have hit targets (keymap.md §8); `Import…`/`Export…` have no key of
  their own but are in the palette. Nothing mouse-only found.
- Pivot path: service → `r` → Run → row → confirm is 4 keys; the card's Next rows make it 2. A missing credential leads to `Add credential…`
  with the host filled in. No copy-paste needed.
- Witch names: none on these screens; "Active action", "scope override" and "private recorder" are plain enough in context.

## Contradictions with `conventions.md` / the capture index

- CONV-06 lists `Esc in Edit command closes the whole run confirm`. Not reproducible: `e`, type, `Esc` returns to the confirm with the typed
  text dropped; capF's `esc` helper sends three Escapes. The two-layer `Esc` in this group is the nmap review (RUN-02).
- capF: "Kind is changed another way (not explored)": `←/→` or `Space` on the Kind row, and the hint line says so when it is focused.
- CONV-02's "offer `Y`" ruling conflicts with a deliberate test for the scope override (RUN-04).

## Noticed, left alone

- First visit to Map draws the `Tour · Map` box over the tree and passes the dismissing key through (CONV-18; `a11-t` first `Space m`).
- Toast `! Imported · no URL filed · 2 skipped` after `Esc skips all` reads like a failed import (group 10).
- Palette query `Run action on matching` did not open the batch menu on the second try with a filter set; capF saw `Stop action on matching
  services` ranked first (group 2).
- The run confirm prints the tool's absolute path over two lines (`/home/user/.cache/…/bin/ffuf`); conventions §5 already lists it.
- `Keychain: memory (tests) · the project stores no secrets` is the test backend's line; the real keychain line was not seen.

## Could not verify

- An in-scope `Enter runs` confirm was never confirmed (by rule), so job start, the `Don't ask again` effect and the live recorder are unchecked.
- Intrusive-action confirm (`Tab to Run, then Enter`), session toggle `S`, credential submenus `with ▸`: not reached.
- Keychain-unavailable state of `map-creds`; `Saving to the keychain…`; `Checking for nmap…`.
- NO_COLOR and 16-colour rendering of the forms (focus read from truecolor `.ansi` only: underline plus bold label, so it should survive).
- The batch `+N more` fold and the help-overlay coverage of form keys: code only.
- Mouse clicks on these dialogs were not sent (a click on a run button could start a tool).

## Extra captures taken (all prefixed `a11-`)

- `dlg-run-confirm/`: `120x40__a11-out-of-scope-edited`, `120x40__a11-out-of-scope-ffuf-name`, `80x24__a11-out-of-scope-ffuf-name`,
  `80x24__a11-out-of-scope-ffuf-edited`, `80x20__`, `60x16__`, `70x12__a11-out-of-scope-ffuf-small`,
  `120x40__a11-nmap-review-out-of-scope-target`
- `dlg-edit-command/`: `120x40__a11-reset-row-focused`, `80x24__a11-ffuf`
- `dlg-scope-rule/120x40__a11-edit-host-focused`, `dlg-cred-form/120x40__a11-secret-typed-and-pasted`, `map-creds/80x24__a11-data-footer`
- `dlg-import-followup/{120x40,80x24,200x60}__a11-origins-checklist`
