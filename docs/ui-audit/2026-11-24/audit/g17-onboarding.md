# Group 17: start, projects, onboarding, tutorial (`g17-onboarding`)

Binary `hexe-before` 0.2.0, lens shell. Captures are `captures/before/<id>/<WxH>__<state>`; mine carry `a17-` in the state name. Source paths are relative to `crates/hexe-tui/src/` unless they start with `assets/`. Instances `a17-f/-e/-p/-n` (all stopped, state removed).

## Summary

1. The first five minutes work end to end and never leave loopback, but the path loses people at four points: `Esc` on the statement drops every later step with no pointer, one stray `Up` on "Your terminal" degrades the whole app with no way back named, Look steps name no key, and chapter 2 sends the user to the palette for an unbound action.
2. My own walk from first launch to the first cast took **65 key presses** (capI's script: 79). Only about 20 of them teach a key the user will use again; 17 are `Enter` on Look or Learned cards and 11 are typing a palette entry name.
3. The tutorial explains Traffic, Map, Recast, insertion points, scans and Settings. It never mentions Ritual, Transmuter, Oracle, Canary, Held, Signals, Apprentice or Quick Cast, and the first-visit tours that do explain some of them are switched off while it runs.
4. Projects: the picker is fast and its dialogs follow the house recipe, but below 150 columns nothing on screen says which project is open, and there is no project menu at any width.
5. Two capI reports did not hold up: the "bright letter" and "lit row" cues are not hue-only (bold underline; `▶ ◀` marks without colour), and the tutorial is not stuck after a resize with the Space menu open (the press is forgotten; pressing it again completes the step).

Counts: 29 findings. Major 8, minor 15, polish 6. Fix now 24, needs owner decision 5.

### Key presses, first launch to first cast (my walk, 120x40, keyboard only)

| Stage | Presses | Teach something | Notes |
|---|---|---|---|
| Picker, statement, terminal, question, `[ Restart ]` | 5 | 0 | five `Enter` |
| 1 Look around | 7 | 3 (`↓`, `?`, `Esc`) | 4 `Enter` on Look/Learned cards; no key named on them for 10 s (TUTORIAL-02) |
| 2 Traffic | 26 | 4 (`/`, `Enter` apply, `v`, `x`) | `/export⏎` 8, `↓ v` 2, 3 `Enter`, `Ctrl+P` + `view: raw` + `Enter` 11 (TUTORIAL-01), `x`, `Enter`. capI typed both full palette names and pressed `Esc`: 40 |
| 3 Getting around | 10 | 6 (`Ctrl+G` `m`, `Ctrl+G` `t`, `Space`, `Ctrl+P`) | two `Esc` the callout does not ask for until 10 s pass |
| 4 Map | 13 | 3 (`→`, `Enter`, `t`) | six `↓` to reach cart with no key named (TUTORIAL-09) |
| 5 Recast to first cast | 4 | 3 (`Ctrl+R`, `Alt+Shift+R`, `Ctrl+Space`) | one `↑` |
| **Total** | **65** | **19** | with the mouse (5xx chip, `raw` switch, cart row) about 45 |

## Works well, leave alone

- The picker: type-to-filter, a `Create project <name>  <path>` row as soon as a new name is typed, `· open now` on the current project, `now: <name>` in the bottom border (`ovl-projects/120x40__open-project`).
- `Switch project?` and `Save project as?`: target, consequence, key line, filled default, same box at all three sizes (`dlg-switch-project/*`, `dlg-save-project-as/*`).
- The statement text itself, and the walkthrough's rule that hexe never touches a trust store or proxy setting (`ovl-walkthrough/80x24__step1-authorized`). Step 2 shows the `Undo:` command next to the trust command. The compressed 60x16 form with `↓ 5 more` keeps `[ I understand ]` on screen.
- "Your terminal" shows the consequence of the highlighted row before it is chosen (`This sets: alternate keys · half-block pictures · 16 colours · plain glyphs`).
- The question card: three answers, time estimate, `The demo shop runs on this machine. Nothing leaves it.`
- The tutorial's status row `Tutorial │ example project · nothing leaves this machine`, the `Not yet · <what the key does>` line after a wrong key, `[ Show me ]`, and the plain-words line that appears after ten seconds.
- Press steps put the awaited key in the status row (`v peek · Esc leave`, `Ctrl+Space cast · Esc leave`).
- Without colour the lit anchor gets `▶ … ◀` marks and bold (`tut-chapter/80x24__a17-nocolor-c1-s1-after-10s`, row 1 `▶Traffic … 20◀`; `ui/tutorial.rs:685-712`); ticks become `[x]`.
- Leaving and resuming: `Tutorial paused · Ctrl+G k continues`, the map card with `✓` per chapter and `leads found 1 of 3`.
- The practice card: tasks tick themselves, hints never give the answer.
- No-TTY start: one line, exit 1 (`cli-errors/no-tty-plain`). `--list-projects` marks the open project with `*` and its pid.

## Findings

### ONBOARD-01  `Esc` on the authorized-use statement skips the terminal step and the tutorial question, and nothing points back
- Severity: major
- Screen: ovl-walkthrough   Sizes: all
- Evidence: `ovl-walkthrough/120x40__a17-esc-on-statement-lands-empty.txt`: an empty Traffic lens whose only guidance is
  `No traffic yet` / `Point your browser at 127.0.0.1:23802` / `Get the CA certificate at http://127.0.0.1:23802/cert`; the toast `Walkthrough closed · it shows again next start` is gone after a few seconds. The tutorial is then reachable only for someone who opens `Ctrl+G` and reads the `Learn` block (`k Start the tutorial`). `app.rs:3235-3243` closes the overlay and does nothing else; the terminal step and the question hang off `Outcome::Acknowledged` only (`app.rs:3245-3254`). The app is fully usable without the statement having been acknowledged.
- Skill: Input, Focus, and Editing ("Keep essential instructions visible while a task is running"); CONV-06
- Change: after `Esc` the user still sees where the help is: the toast names the tutorial (`Walkthrough closed · Ctrl+G k starts the tutorial`), and the empty Traffic state of a project with no traffic carries one line `New here? Ctrl+G k starts the tutorial`.
- Acceptance: fresh state dir, `Enter` (Temporary project), `Esc`: the screen shows the tutorial's key in the empty state after the toast has gone.
- Bucket: fix now for the pointer. Needs owner decision for whether an unacknowledged statement should keep sending tools unavailable: (a) leave as is, it shows again next start; (b) `Esc` returns to the picker; (c) keep the lens open but refuse sends until acknowledged. Recommend (a) plus the pointer.
- Files: `app.rs`, `tools/` empty state of the Traffic list, `onboarding.rs`
- Verified by: live run

### ONBOARD-02  One `Up` and `Enter` on "Your terminal" turns the whole app to 16 colours and ASCII glyphs, saved, with no way back named
- Severity: major
- Screen: ovl-terminal   Sizes: all
- Evidence: `ovl-terminal/120x40__a17-up-from-other-linux-console.txt`:
  `┃▸ Linux console` / `┃  Other            (best guess)` / `┃ This sets: alternate keys · half-block pictures · 16 colours · plain glyphs` / `┗ ↓ choose · Enter use · Esc skip (auto)`.
  After `Enter` (`…__a17-after-linux-console-chosen`): the question card's cursor is `>`, the `.ansi` holds no truecolor code (0 matches for `38;2`), no toast, and `config.toml` now has `[ui] terminal = "linux-console"`. The preselected row is the last of 14 (`onboarding/terminal.rs:133-136`), so the nearest row is the most degraded profile; the footer names only `↓` (`ui/onboarding/terminal.rs:163`) although `Down` does nothing there and `Up` does. The move itself is not silent (cursor and `This sets:` line change); what is missing is any statement after `Enter` of what changed and where to change it.
- Skill: Input, Focus, and Editing › Destructive action ("choose confirmation proportional to reversibility"); Terminal Capability Policy ("Explicit application settings take precedence")
- Change: after choosing a row the user gets a toast such as `Terminal: Linux console · 16 colours, plain glyphs · Settings › Display changes it`; the footer reads `↑↓ choose`; `Other (best guess)` stays the default but a profile that lowers colour or glyphs below what was detected is applied only after the user has seen that line (the existing `This sets:` line in `warn` with `fewer colours than detected`).
- Acceptance: fresh start, `Enter`, `Enter`, `Up`, `Enter`: the status row names the chosen terminal and `Settings › Display`; the footer of the dialog shows both arrows.
- Bucket: fix now
- Files: `onboarding/terminal_app.rs`, `ui/onboarding/terminal.rs`
- Verified by: live run

### TUTORIAL-01  Chapter 2 step 6 sends the user to the palette for an unbound action; the obvious query runs something else and the second part is ticked before it is done
- Severity: major
- Screen: tut-chapter   Sizes: all
- Evidence: live at 120x40 (same text in `tut-chapter/120x40__c2-s6-raw-brief.txt`):
  `┃ brief folds, raw shows every byte. Switch to raw, then back. ┃` / `┃ ○ show raw · palette › View: raw` / `┃ ✓ back to brief · palette › View: brief`, status row `palette raw · palette brief · Esc leave`.
  `Ctrl+P`, `raw`, `Enter` ran the first hit `Message: Toggle Raw | Render` (`Navigation: View: raw` is second); the step did not move and nothing said why. `Ctrl+P`, `view: raw`, `Enter` completed the step at once, without ever going back to brief, because a part that holds when the step starts counts as done (`tutorial/mod.rs:690-695`). `view.raw` / `view.brief` have no default chord (`assets/keymap.default.toml:415`); the `brief  raw  hex` switch on the pane title is clickable but the callout does not point at it. This step is 11 of chapter 2's 26 presses (24 of capI's 40).
- Skill: Input, Focus, and Editing ("Show a short footer for currently available actions"); State and Async Work (state the result of an action)
- Change: the callout points at the `brief  raw  hex` switch (its anchor) and says `click raw, then brief, or Ctrl+P and type view`; the `back to brief` part starts unticked and ticks only after raw was shown; the status row does not print `palette raw` as if it were a key; a palette action the step refuses says so (`Not yet · …`).
- Acceptance: at the step, the second part shows `○`; after `View: raw` the step stays open with `✓ show raw` / `○ back to brief`; after `View: brief` it completes.
- Bucket: fix now for the three points above. Whether `view.raw` / `view.brief` get default chords is the owner's (report: this is the only step in chapters 1–5 that needs typed palette text).
- Files: `assets/tutorial/chapters.toml:212-230`, `tutorial/mod.rs`, `ui/tutorial.rs` (hint text)
- Verified by: live run

### TUTORIAL-02  Look steps and Learned cards name no key: the status row shows only `Esc leave`
- Severity: major
- Screen: tut-chapter   Sizes: all
- Evidence: the first tutorial screen, `tut-chapter/120x40__c1-s1-intro.txt`:
  `┃ Someone browsed the Acme demo shop for you. These are the 20 ┃` / `┃ requests HEXE saw.` / `┃ [ Show me ]                     [ Next ]  [ Back ]  [ Skip ] ┃` and last row `Tutorial │ Recording the example session…      Esc leave`. The sentence `Read the lit list, then press Enter or click [ Next ].` appears only after ten seconds (live). Same on every Look step and every `Learned ·` card (17 of the 65 presses). Press steps do put their key in the row (`v peek · Esc leave`). `tutorial.next` is filtered out of the hint list in `ui/tutorial.rs:630-652`.
- Skill: Input, Focus, and Editing ("Show a short footer for currently available actions")
- Change: on a step that `Enter` completes, the status row reads `Enter next · Esc leave`.
- Acceptance: start the tutorial; the last row of step 1 contains `Enter next` at 80x24, 120x40 and 200x60 before any key is pressed.
- Bucket: fix now
- Files: `ui/tutorial.rs`
- Verified by: live run

### TUTORIAL-03  At 80x24 the callout of the first steps is one line and its words are cut; title and step count are dropped
- Severity: major
- Screen: tut-chapter   Sizes: 80x24
- Evidence: `tut-chapter/80x24__c1-s1-intro.txt` row 23: `Someone browsed the Acme demo shop… [ Show me ]   [ Next ]  [ Back ]  [ Skip ]` (the half that says what the list is, `These are the 20 requests HEXE saw`, is gone); `80x24__c1-s3-press-down.txt`: `Move with the arrows or the wheel. A click s… [ Show me ]   [ Back ]  [ Skip ]`. Live at 80x24 (step 3 after a wrong key): `Not yet · ↓ moves the selection in the list [ Show me ]    [ Back ]  [ Skip ]`, the nudge replaces the instruction. The step has short words that would fit (`short = "These are the {n} requests HEXE saw."`, `assets/tutorial/chapters.toml:65`) but they are used only under 70 columns (`ui/tutorial.rs:43,92`); the one-line form drops the title first and then ellipsizes (`ui/tutorial.rs:886-900`). It happens where the lit anchor is the whole list, so no box fits; steps with a smaller anchor get the full box at 80x24.
- Skill: Responsive Behavior ("Use constraints and content priorities"); CONV-04
- Change: when the callout is one line, it uses the step's short words whenever the full ones do not fit, and gives up `[ Show me ]` before it cuts a word; or it takes two rows from the lit list.
- Acceptance: 80x24, tutorial step 1: row 23 holds a complete sentence and `[ Next ]`; no `…` inside the instruction on steps 1–3.
- Bucket: fix now
- Files: `ui/tutorial.rs`, `assets/tutorial/chapters.toml` (a `short` for step 3)
- Verified by: capture, and the one-line form live at 80x24

### TUTORIAL-04  Most witch-themed names are never explained; the tours that explain some are off during the tutorial
- Severity: major
- Screen: tut-chapter, tut-complete, tour-box   Sizes: all
- Evidence: `assets/tutorial/chapters.toml` (all eight chapters) contains no occurrence of Ritual, Transmuter, Oracle, Canary, Held, Signals, Apprentice or Quick Cast. The user meets these names in step 2 of chapter 3 (the Go menu, `tut-chapter/120x40__c3-s2-go-menu-open`) and in the Space menu of step 5 (`ritual`, `transmute…`, `z cast a check…`, live) with nothing said about them. The last card lists ten keys and no places (`tut-complete/120x40__skipped-through.txt`). First-visit tours exist for held, map, findings, signals, jobs, bench, ritual, recast, transmuter, apprentice, but are "never during the tutorial and never in the quiet minutes after it" (`assets/tutorial/tours.toml:1-5`), there is none for Canary or Quick Cast, and three do not say what the thing is: Ritual `Mark the positions where payloads go, choose the payloads for each, then F4` (not: it sends one request per payload), Apprentice `Tier 1 reads this project and never sends…` (not: an AI agent you connect), Signals names only the Oracle half. What is explained at first sight: Recast (`Ctrl+R makes it yours to change`), cast (`Cast it once as it is`), Map, bench (`The scan on the bench`, Bench tour), Held (tour and tip), Oracle payload (`an address that tells HEXE when something calls it`), Transmuter (`peels the layers it recognises`).
- Skill: Visual Hierarchy and Accessibility ("Meaningful labels"); owner's rule 3 (a new user must be able to tell what each one does)
- Change: each name gets one plain clause at the moment it is first on screen.
- Acceptance: for each of the eight names, a capture of the tutorial or of a first visit shows a sentence of the form `<Name>: <what it does>`.
- Bucket: needs owner decision. Options: (a) the Go-menu step of chapter 3 gains a Look card that reads the menu out (`Held: requests waiting for you · Signals: callbacks and canaries · Ritual: one request, many payloads · Transmuter: encode and decode · Apprentice: an AI helper, off until you start it`), and the Space-menu step names Quick Cast; (b) the Go menu itself shows a muted one-line description for the highlighted row, always; (c) only fix the three tour texts and add Canary and Quick Cast tours. Recommend (b) plus the tour texts of (c): it serves people who skip the tutorial too.
- Files: `assets/tutorial/chapters.toml`, `assets/tutorial/tours.toml`, `shell/quick_menu.rs`
- Verified by: capture and code (asset text)

### TUTORIAL-05  The CA and proxy steps do not appear on the Full-tutorial path until the last card of chapter 8
- Severity: major
- Screen: ovl-walkthrough, tut-question, tut-complete   Sizes: all
- Evidence: live: statement `Enter` → Your terminal `Enter` → question `Enter` → `Start the tutorial?` `Enter` → chapter 1; walkthrough steps 2–4 never opened although step 1's strip promised `1 Authorized use › 2 Trust the CA › 3 Proxy settings › 4 Check` and its text says `The next steps show how to trust hexe's CA and use its proxy`. They return only on `Esc` at the question (`tutorial/app_live.rs:701-709`) or from `[ Set up my browser ]` on the completion card (`tut-complete/120x40__skipped-through.txt`, `tutorial/app_tutorial.rs:1257`). Leaving the tutorial midway shows `Tutorial paused · Ctrl+G k continues` and a wrap tip (`tut-chapter/120x40__paused-esc-leave.txt`), nothing about the browser. The palette entry `First-run walkthrough…` is the only other route.
- Skill: Input, Focus, and Editing ("Keep essential instructions visible while a task is running")
- Change: a user who chose the tutorial is told when the browser set-up comes, and can reach it from the paused state.
- Acceptance: after the question, a line on screen says where the CA and proxy steps went; the tutorial map card (`Ctrl+G k`) offers `[ Set up my browser ]`.
- Bucket: needs owner decision (order of the first run). Options: (a) keep the order, add `Browser set-up comes after the tutorial · Ctrl+G k has it` to the `Start the tutorial?` dialog and a `[ Set up my browser ]` button on the map card; (b) finish the four walkthrough steps before the question; (c) leave. Recommend (a).
- Files: `tutorial/app_example.rs`, `ui/tutorial.rs` (map card), `tutorial/app_tutorial.rs`
- Verified by: live run

### START-01  Below 150 columns nothing says which project is open, and there is no project menu
- Severity: major
- Screen: menu-project   Sizes: 80x24, 120x40 (label present at 200x60)
- Evidence: `menu-project/120x40__opened-recent.txt` last row: `0/0 │ Intercept off       / filter · ^G go to · F8 mode · . pivot · ^R recast · ^T intercept · ^P palette · Space menu` and row 1 `Traffic  proxy   / filter…`: no name anywhere. `200x60__label-on-rail-200x60.txt` row 1: `◆ gamma         │ proxy …`. In a temporary project the only cue is the start toast `Temporary · Save project as… keeps it` (`menu-project/120x40__temp-status-line.txt`), which expires; after that a temporary project and a saved one look the same at 120 columns (my `ovl-walkthrough/120x40__a17-esc-on-statement-lands-empty.txt`). The name shows only while an overlay is open (`Traffic › Open project │ Intercept off │ ◆ gamma`, drawn in the backdrop colour, GLOBAL-10). A click on the rail label opens the Open-project picker directly (`menu-project/200x60__click-project-label.txt`); the menu the inventory lists (`app.rs:4712`: New, Open, Recent, Save as) was not reachable by click or key in the lens shell. Project actions have no chords and no Space-menu or Go-menu row; the palette is the only keyboard route, and `Open project` ranks `Open example project` first.
- Skill: Choose the Layout from the Work ("the data they must keep in view"); Responsive Behavior ("content priorities"); Input, Focus, and Editing › Mouse support
- Change: the project name (and `temporary` in the warning colour for an unsaved one) is on screen at every supported width, and one visible control opens New / Open / Recent / Save as.
- Acceptance: 80x24 and 120x40, no overlay: the capture contains `◆ <project>`; in a temporary project it contains `◆ temporary` after the start toast has expired; `Ctrl+G` or `Space` shows a row that opens the project picker.
- Bucket: needs owner decision (status-row priorities and a new menu row). Options: (a) `◆ name` joins the pinned left segment of the status row and gives way after the listener, and the Space menu's App column gains `project…`; (b) the name goes at the right end of the context line; (c) only the temporary state is shown (`◆ temporary` in warn). Recommend (a).
- Files: `ui/status_bar.rs`, `shell/quick_menu.rs`, `app.rs:4712`
- Verified by: capture and live run (120x40)

### START-02  An argument error prints one line and then the whole help
- Severity: minor
- Screen: cli-errors   Sizes: n/a
- Evidence: `cli-errors/bad-flag.txt` (55 lines): `hexe: unknown argument '--bogus'` / blank / `hexe 0.2.0: HEXE, the HTTP EXploitation Engine` / … / `[exit 2]`; same for `--project` without a value, `--temp --example`, a stray word. On a 24-row terminal the error is off the top. `main.rs:83-89`.
- Skill: Terminal Capability Policy › Interactive terminal ("support plain output or explain"); Input, Focus, and Editing ("Durable errors need a retrievable location")
- Change: the error, then at most the usage line and `Try 'hexe --help'`.
- Acceptance: `hexe --bogus 2>&1 | wc -l` is 4 or less and the first line is the error; exit 2.
- Bucket: fix now
- Files: `main.rs`, `cli.rs`
- Verified by: capture

### START-03  `--list-projects` on an empty directory says a `default` project is created on first start
- Severity: minor
- Screen: cli-errors   Sizes: n/a
- Evidence: `cli-errors/list-projects-empty.txt`: `(none yet; hexe creates 'default' on first start)`; a first start shows the picker with `Temporary project` and `New project` and creates nothing named default (`startup-prompt/120x40__empty.txt`). `project.rs:366`.
- Skill: Visual Hierarchy and Accessibility ("Meaningful labels")
- Change: `(none yet; start hexe and type a name, or hexe --project <name>)`.
- Acceptance: the string `default` is absent from the output.
- Bucket: fix now
- Files: `project.rs`
- Verified by: capture

### START-04  The picker's refusal row sits above the selected row, differs by colour only, and names a row that is not there
- Severity: minor
- Screen: startup-prompt, ovl-projects   Sizes: all
- Evidence: `startup-prompt/120x40__error-no-project-at-path.txt`: `┃  No project at /nonexistent-capI-dir/x · New project… creates it` / `┃▸ Open /nonexistent-capI-dir/x` / `┃  Create project in /nonexistent-capI-dir/x`. The cursor is still on the row that just failed; the row that would fix it is called `Create project in …`, not `New project…`. In the `.ansi` the refusal differs from a normal row only by `38;2;244;112;103` (no `✗` or `!`). Same shape for `gamma is open in another hexe · pid 3533891` (`ovl-projects/120x40__error-open-in-another-hexe.txt`). `project_picker.rs:189,270-293`, `ui/overlay.rs:1426`.
- Skill: Visual Hierarchy and Accessibility ("Pair status colors with text or shape"); conventions 1.7 (error: headline, reason, next step) and 1.8 (level glyph)
- Change: the refusal starts with `✗ ` (or `! ` for the lock), names the real row (`Create project in … makes it`), and after a not-found refusal the cursor moves to that Create row.
- Acceptance: type `/nonexistent/x`, `Enter`: row 2 starts with `✗`, the `▸` is on `Create project in /nonexistent/x`.
- Bucket: fix now
- Files: `project_picker.rs`, `ui/overlay.rs`
- Verified by: capture

### START-05  `Enter` on `New project` with nothing typed does nothing while the footer says `Enter open`
- Severity: minor
- Screen: startup-prompt   Sizes: all
- Evidence: `startup-prompt/80x24__a17-enter-on-new-project-row.txt`: after `Down`, `Enter` the screen is unchanged: `┃▸ New project  type a name, or a path` / `┗ hexe ━━━ Enter open · Esc quit ┛`; no message. In the in-app picker the same state is an honest disabled row (`Type a project name  letters, digits, - _ .`, `ovl-projects/120x40__new-project.txt`).
- Skill: Input, Focus, and Editing (footer hints true in this state); CONV-17
- Change: the row either is drawn as the hint it is (muted, not selectable, like the in-app one) or `Enter` on it answers `Type a name first`.
- Acceptance: fresh start, `Down`, `Enter`: a visible response, or the cursor cannot rest on that row.
- Bucket: fix now
- Files: `project_picker.rs`, `startup.rs`
- Verified by: live run

### START-06  `Start the tutorial?` says the temporary project comes back and that it will be deleted
- Severity: minor
- Screen: dlg-example-open   Sizes: all
- Evidence: `dlg-example-open/80x24__from-question.txt`: `┃        temporary is closed and comes back after.       ┃` / `┃          The temporary project will be deleted         ┃`. Nine body lines for one question. `tutorial/app_example.rs:178`.
- Skill: Input, Focus, and Editing › Destructive action ("Show the exact target and consequence")
- Change: for a temporary project only the true line is shown (`The temporary project is deleted · Save project as… keeps it`); the "comes back after" line stays for named projects.
- Acceptance: first start, Full tutorial: the dialog does not contain `comes back after`.
- Bucket: fix now
- Files: `tutorial/app_example.rs`
- Verified by: capture and live run

### START-07  `Close the example project?` cuts the restart target
- Severity: minor
- Screen: dlg-example-close   Sizes: all
- Evidence: `dlg-example-close/120x40__data.txt`: `┃HEXE restarts into /home/user/.cache/hexe-ui-audit/capI…┃` (flush against both borders, the project name, which is the leaf, is the part cut). `tutorial/app_example.rs:216`.
- Skill: Destructive action (exact target); CONV-04
- Change: the line names the project (`HEXE restarts into demo1`) the way `Switch project?` does (`hexe restarts in beta`), or wraps.
- Acceptance: the dialog body shows the project name whole, with a margin, at 80x24.
- Bucket: fix now
- Files: `tutorial/app_example.rs`
- Verified by: capture

### ONBOARD-03  Walkthrough step 4 sends the user to places the lens shell does not have
- Severity: minor
- Screen: ovl-walkthrough   Sizes: all
- Evidence: `ovl-walkthrough/80x24__step4-check-empty.txt`: `┃ Requests show up in Proxy › HTTP history. Set the scope in Target before you ┃` / `┃ test. The palette reopens this walkthrough.` The screen behind it is titled `Traffic` and the scope lives in `Map › scope`.
- Skill: Visual Hierarchy and Accessibility ("Meaningful labels"); CONV-10 (local fix)
- Change: `Requests show up in Traffic. Set the scope in Map › scope before you test.`
- Acceptance: step 4 in the lens shell contains neither `HTTP history` nor `Target`.
- Bucket: fix now
- Files: `onboarding.rs` (step text)
- Verified by: capture

### TUTORIAL-06  Two `Esc` meanings in one status row, and none while a menu is open
- Severity: minor
- Screen: tut-chapter   Sizes: all
- Evidence: live, help open in chapter 1: `Tutorial │ example project · nothing leaves this machine      Esc back · Esc leave`; Space menu open: `Space menu · Esc back · Esc leave`. With the Go menu open the row shows only `Esc leave` although `Esc` there closes the menu (`tut-chapter/120x40__c3-s2-go-menu-open.txt`). Which `Esc` leaves is decided by "the first one that changed nothing" (`tutorial/app_tutorial.rs:500-510`).
- Skill: Input, Focus, and Editing › Multi-key shortcuts ("resolve Escape/prefix ambiguity"); CONV-06 (local fix)
- Change: while an overlay is open the row shows `Esc close`; `Esc leave` (leave the tutorial) is shown only when `Esc` would do that.
- Acceptance: at chapter 1 step 5 press `?`: the last row contains `Esc` once.
- Bucket: fix now
- Files: `ui/tutorial.rs:630-652`
- Verified by: live run

### TUTORIAL-07  Status hints with a key and no verb
- Severity: minor
- Screen: tut-chapter   Sizes: all
- Evidence: live: chapter 2 step 7 `Esc back · x · Esc leave`; chapter 4 step 2 `→ · Esc leave`; chapter 4 step 7 `t · Esc leave`. The callout of step 7 says `click clear in the top line` and never names `x` (`assets/tutorial/chapters.toml:235`).
- Skill: Input, Focus, and Editing (footer); conventions 1.3 (`key verb`)
- Change: `x clear filter`, `→ expand`, `t traffic`; the step-7 words name both ways (`click clear, or x`).
- Acceptance: no hint in the tutorial's status row is a bare key.
- Bucket: fix now
- Files: `ui/tutorial.rs`, `assets/tutorial/chapters.toml`
- Verified by: live run

### TUTORIAL-08  A resize across 100 columns forgets that the step's key was pressed
- Severity: minor
- Screen: tut-chapter   Sizes: resize 120x40 → 80x24 → 120x40
- Evidence: chapter 3 step 5, `Space` (menu open), resize to 80x24, `Esc`: the menu closes and the step stays `5 of 6` with the row `Space menu · Esc leave` (`tut-chapter/80x24__a17-c3-s6-after-space-resize-esc.txt`). `Space`, `Esc` again completes it. A resize 120 → 100 → 120 does not lose it. The step state, including `armed`, is rebuilt when the layout level changes (`tutorial/mod.rs:473`, `:674`, `:707`). capI's "stuck" is this; it is recoverable, but the screen does not say the press must be repeated.
- Skill: Responsive Behavior ("preserve state when they reappear")
- Change: a resize keeps the step's progress.
- Acceptance: the key sequence above ends on `6 of 6`.
- Bucket: fix now
- Files: `tutorial/mod.rs`, `tutorial/app_tutorial.rs`
- Verified by: live run

### TUTORIAL-09  "Select" steps name no key; reaching cart takes six presses
- Severity: minor
- Screen: tut-chapter   Sizes: all
- Evidence: live, chapter 4 step 4: `┃ Select cart: the path where the shop takes an amount.` with `Esc leave` in the status row; cart is the seventh row of the tree. Chapter 5 step 1: `┃ The cart takes an amount. Select this request.` (`tut-chapter/120x40__c5-s1-select-lit.txt`); "this" is the one row left at normal brightness while the selection bar, on the row below, is the strongest thing on screen (`.ansi` row 14 keeps `48;2;51;65;90`). Chapter 2 step 2 does it right: `Select it (↓ or a click), then v peeks`.
- Skill: Input, Focus, and Editing (discoverable focus movement)
- Change: both steps say `(↑ ↓ or a click)`; while a step asks to select the lit row, the selection bar on another row is dimmed like the rest.
- Acceptance: the two callouts contain an arrow key; in the `.ansi` of chapter 5 step 1 no unlit row has the selection background.
- Bucket: fix now
- Files: `assets/tutorial/chapters.toml:373,427`, `ui/tutorial.rs:656-680`
- Verified by: live run and capture

### TUTORIAL-10  Tour boxes: the pointer overwrites the title, the box covers the rows it describes, and the dismissing key edits what is under it
- Severity: minor
- Screen: tour-box   Sizes: all
- Evidence: `recast/120x40__tour-box-first-visit.txt` row 3: `━┏ To▲r · Recast ━━━━`. The tutorial's own callout guards against this ("Never into the title or the count", `ui/tutorial.rs:1001`); the tour's does not (`ui/live.rs:536-548`). `tour-box/120x40__map.txt`: the box lies over tree rows 2–7, the only rows the tree has (`▸  ▼ 127.0.0.1              ┃ Host, service, path: every host HEXE has seen…`). `tip-strip/120x40__after-held-tour.txt`: the Held box covers the pending row it talks about (`▸• 1 → GET     http://127.0┃ [ OK ] …`) and the status row reads `1 pending  2:1`: the `Enter` that was meant to dismiss it put the caret on line 2 of the held request (before: `1:1`, `tour-box/120x40__held.txt`), and the box was still up. The tours anchor on `region:context line` (`assets/tutorial/tours.toml`), so "never covers its anchor" protects the top line, not the list.
- Skill: Anti-Patterns › Global mnemonic shortcuts consume text input; Rendering (stale or overwritten cells). CONV-18 is the app-wide ruling; this is the damage in this group.
- Change: the pointer glyph never lands inside the title; a tour box is placed beside or below the pane it describes (the exchange column at 100+ columns, the bottom rows under it).
- Acceptance: first visit to Recast: the title reads `Tour · Recast`; first visit to Map at 120x40: rows 2–7 of the tree are readable with the box open.
- Bucket: fix now (placement and glyph; the key pass-through itself is CONV-18)
- Files: `ui/live.rs:425-557`, `assets/tutorial/tours.toml`
- Verified by: capture

### TUTORIAL-11  Tip strip: compact chord in prose, a mouse-or-palette-only `Don't show again`, and the dismiss hint dropped at 80 columns
- Severity: minor
- Screen: tip-strip   Sizes: all
- Evidence: `tut-chapter/120x40__paused-esc-leave.txt`: `[ OK ]  [ Don't show again ]        any key carries on · ^P palette › Don't show again`; `tour-box/80x24__held.txt`: `[ OK ]  [ Don't show again ]                     ^P palette › Don't show again` (the half that says how to dismiss is the one cut). The strip takes 3 of 24 rows. `ui/live.rs:405`.
- Skill: Input, Focus, and Editing (keyboard access to every control); CONV-01 and CONV-22 (local fixes)
- Change: the line reads `any key carries on · Ctrl+P › Don't show again`; at 80 columns the palette half gives way first.
- Acceptance: 80x24 with a tip: the strip contains `any key carries on`; no `^P` outside the last row.
- Bucket: fix now
- Files: `ui/live.rs`
- Verified by: capture

### TUTORIAL-12  `Forget tutorial progress?` key line says `Enter` forgets and `Enter` stays
- Severity: minor
- Screen: dlg-tutorial-reset   Sizes: all
- Evidence: `dlg-tutorial-reset/120x40__data.txt`: `┃      Y or Tab, Enter forgets · Enter or Esc stays      ┃`. `tutorial/app_tutorial.rs:1132`.
- Skill: Input, Focus, and Editing › Destructive action; CONV-02 (local fix)
- Change: `Y forgets · Esc keeps it`.
- Acceptance: the key line names `Enter` at most once.
- Bucket: fix now
- Files: `tutorial/app_tutorial.rs`
- Verified by: capture

### START-08  The first-launch picker never mentions the example project or the tutorial
- Severity: minor
- Screen: startup-prompt   Sizes: all
- Evidence: `startup-prompt/120x40__empty.txt`: two rows, `Temporary project  deleted on quit unless saved` and `New project  type a name, or a path`. The tutorial is reached only by taking the temporary project and answering three more overlays; `hexe --example` is mentioned only in `--help`. Once projects exist there is no "Recent" heading and no date, only `name  full path`.
- Skill: empty state (conventions 1.7: say how to fill it)
- Change: with no projects yet, a third row `Example project  a demo shop on this machine · the tutorial runs here`.
- Acceptance: fresh state dir: the picker lists three rows; `Enter` on the third opens the example project.
- Bucket: needs owner decision (adds a row to the start screen). Options: (a) the row above; (b) a muted line under the list `New here? Temporary project, then Full tutorial`; (c) leave. Recommend (a).
- Files: `project_picker.rs`, `startup.rs`
- Verified by: capture

### ONBOARD-04  After `Esc` on the question a toast and walkthrough step 2 arrive together
- Severity: minor
- Screen: tut-question   Sizes: all
- Evidence: `tut-question/120x40__esc-decide-later-walkthrough-2-opens.txt`: box `First-run walkthrough · 2 of 4` with the status row `Traffic │ Intercept off      Asked again next start · Settings › Tutorial changes it`: the toast refers to a card that is gone, under a dialog about something else, and the status row has lost `› First-run walkthrough`. `tutorial/app_live.rs:701-709`.
- Skill: Input, Focus, and Editing › Modal dialog
- Change: the note is a line inside walkthrough step 2 (`Tutorial: asked again next start`), or is shown when the walkthrough closes.
- Acceptance: `Esc` at the question: the status row reads `Traffic › First-run walkthrough │ …`.
- Bucket: fix now
- Files: `tutorial/app_live.rs`
- Verified by: capture

### TUTORIAL-13  "Each name has one bright letter" is wrong without colour, and the letter is invisible in a monochrome reading of the screen
- Severity: polish
- Screen: tut-chapter   Sizes: all
- Evidence: `tut-chapter/120x40__c3-s2-go-menu-open.ansi`, Map row: `^[[1;4m^[[38;2;255;140;66mM^[[0m…ap`: bold, underlined, accent. With `NO_COLOR` the same cell is `^[[1;4m` (`captures/conv/120x40__nocolor-space-menu.ansi`), so the cue survives as an underline, not as brightness. This contradicts capI and conventions §2 ("the tutorial's 'one bright letter' … colour only"): it is not hue-only. `assets/tutorial/chapters.toml:268`.
- Skill: Visual Hierarchy and Accessibility ("Pair status colors with text or shape")
- Change: `Each name has one underlined letter. Press m.`
- Acceptance: the step's words contain `underlined`.
- Bucket: fix now
- Files: `assets/tutorial/chapters.toml`
- Verified by: capture

### TUTORIAL-14  Learned lines list keys the chapter did not teach
- Severity: polish
- Screen: tut-chapter   Sizes: 100 columns and wider for the Traffic one
- Evidence: live at 120x40: `Learned · / filter · v peek · Enter open · Esc back · brief and raw` although from 100 columns the "open" step is replaced by a Look card (`chapters.toml:203-210`) and `Esc` in step 7 changes nothing on a two-column screen; `Learned · → expand · Enter open the card · v peek · t requests in Traffic`: no Map step uses `v`.
- Skill: Visual Hierarchy and Accessibility (meaningful labels)
- Change: a Learned line lists only what the chapter's steps had the user do at this width.
- Acceptance: at 120x40 the Traffic line has no `Enter open`; the Map line has no `v peek`, or a step teaches it.
- Bucket: fix now
- Files: `assets/tutorial/chapters.toml:131,337`
- Verified by: live run

### TUTORIAL-15  Practice card outside the example project is labelled `example project`
- Severity: polish
- Screen: tut-practice   Sizes: all
- Evidence: `tut-practice/80x24__outside-example.txt` last row: `Practice │ example project                                           Esc close` while the card says `Practice runs in the example project…` and offers `[ Open example project ]`. `ui/live.rs:174,189`. The row also lacks `Enter open example project`.
- Skill: Input, Focus, and Editing (footer true in this state)
- Change: outside the example the row reads `Practice │ <project>      Enter open example project · Esc close`.
- Acceptance: the capture above without `│ example project`.
- Bucket: fix now
- Files: `ui/live.rs`
- Verified by: capture

### TUTORIAL-16  Completion card after skipped chapters: an orphan sentence and an odd status label
- Severity: polish
- Screen: tut-complete   Sizes: all
- Evidence: `tut-complete/120x40__skipped-through.txt`: first body line `┃ An error page.` under `1 of 3 leads`, and the status row `Tutorial │ Practice tasks · palette`. The key list is right-clipped to the border (`peek a request or a card┃`).
- Skill: Visual Hierarchy and Accessibility (meaningful labels)
- Change: `You found 1 of 3: an error page that prints its stack trace.`; status `Tutorial │ complete`; one cell of margin.
- Acceptance: the first body line is a full sentence naming the count.
- Bucket: fix now
- Files: `ui/tutorial.rs:1296-1330`, `assets/tutorial/chapters.toml`
- Verified by: capture

### ONBOARD-05  The walkthrough box keeps 26 rows for 6–12 lines of text
- Severity: polish
- Screen: ovl-walkthrough   Sizes: 80x24, 120x40, 200x60
- Evidence: `ovl-walkthrough/80x24__step1-authorized.txt`: text ends on row 14, rows 15–21 are empty, the box covers rows 2–23 of 24; at 120x40 rows 20–31 of the box are empty. The buttons are bottom-right, far from the text.
- Skill: Visual Hierarchy and Accessibility ("stable spacing"); app-patterns (compose only what the task needs)
- Change: none proposed by me.
- Bucket: needs owner decision (look). Options: (a) keep the fixed height so the four steps do not jump; (b) fit the height to the tallest step at this width; (c) fit per step. Recommend (a) or (b); (c) makes `Enter` land on a moving button.
- Files: `ui/onboarding.rs:304`
- Verified by: capture

### START-09  Picker rows repeat the name inside a full absolute path
- Severity: polish
- Screen: startup-prompt, ovl-projects   Sizes: all
- Evidence: `startup-prompt/80x24__several-projects.txt`: `┃  delta-with-a-long-project-name-to-test-truncation  …e-to-test-truncation┃` and `┃  gamma  /home/user/.cache/hexe-ui-audit/capI-p/data/projects/gamma       ┃`; `ovl-projects/80x24__open-project.txt`: `gamma  …/user/.cache/hexe-ui-audit/capI-p/data/projects/gamma · open now` (the path is cut from the left only on the row that also carries `· open now`). For projects in the default folder the path adds nothing; there is no last-opened time to tell old from new.
- Skill: Visual Hierarchy and Accessibility (labels before decoration); conventions §5 (absolute paths cut inconsistently)
- Change: rows in the default projects folder show `name   opened <when>`; only projects elsewhere show their path.
- Acceptance: the `gamma` row at 80x24 has no `/home/`.
- Bucket: fix now
- Files: `project_picker.rs`, `ui/overlay.rs:1323`
- Verified by: capture

## Noticed, left alone

- Space-menu sheet at 120x40 leaves the text of the pane behind it showing at the right edge (`spatch`, `export`, `gs)`, `render_csv` right of the App column; live, tutorial chapter 3) (group 2).
- Help overlay inside the tutorial: `Here: global > proxy > history > list` and the group `History table` (CONV-11).
- Palette: `raw` ranks `Message: Toggle Raw | Render` above `Navigation: View: raw`; `Open project` ranks `Open example project` first (group 2).
- Toast `✓ Sent to Recast #1 · Alt+Shift+R shows it` names a chord that needs the kitty protocol or Alt; fine under tmux, unchecked elsewhere (group 4).
- The empty Traffic state says `Select one in HTTP history` (CONV-10, group 3).
- Status row under `Switch project?` at 200x60 drops `◆ gamma` (`dlg-switch-project/200x60__data`), present at 80 and 120 (GLOBAL-10 area).
- capI's "stray `l`, `ry`, `ual` right of the walkthrough border" is the text of the pane behind the box (`Ctrl+R Recast · Alt+I Ritual`), not a rendering fault.

## Could not verify

- Chapters 6–8 step by step (read as asset text only), the destructive variant of `Switch project?`, picker states `Checking…` and `No data directory`.
- Tours for findings, apprentice, bench, ritual, transmuter and the tips other than wrap and held (text read from the assets; not seen on screen).
- 16-colour rendering of the lit anchor (bold only, `ui/tutorial.rs:688-697`): code only. NO_COLOR was checked live.
- `Start over` on the tutorial map and what it asks before forgetting progress.
- The `Alt+Shift+R` step on a terminal with neither the kitty protocol nor a working Alt.
- A real mouse; clicks were synthetic SGR reports (one click on `[ Back ]` at 80x24 did not register and I did not chase it).

## Extra captures taken

- `ovl-walkthrough/120x40__a17-esc-on-statement-lands-empty`
- `ovl-terminal/120x40__a17-up-from-other-linux-console`
- `ovl-terminal/120x40__a17-after-linux-console-chosen`
- `startup-prompt/80x24__a17-enter-on-new-project-row`
- `tut-chapter/80x24__a17-c3-s6-after-space-resize-esc`
- `tut-chapter/80x24__a17-nocolor-c1-s1-after-10s` (shows step 2 with the `▶ ◀` marks; the name says s1)
- `tut-chapter/80x24__a17-nocolor-c1-s1-line` (same step; kept, not overwritten)
